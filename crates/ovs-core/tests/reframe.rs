//! `/api/track/reframe`: a wide clip in an upright frame is moved so that the one in it stays in the frame. The file is
//! made: a card goes across a wall, then a hard cut to another place where it stands at the right. The person's models are
//! scripted: a finder that knows where the card is, and an outliner that masks it.
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ovs_core::models::Models;
use serde_json::{Value, json};

use crate::agent_models::{Hub, ScriptedEngine, core_with, job_done};
use crate::common::*;

/// Frames of each of the two shots.
const SHOT: i64 = 60;
const CARD: (f64, f64) = (40.0, 60.0);
/// The picture is drawn this wide in the frame of 1080x1920 it fills.
const WIDE: f64 = 1920.0 * 16.0 / 9.0;
const REACH: f64 = (WIDE - 1080.0) / 2.0;

/// The card's left top on a frame of the file.
fn card(n: i64) -> (f64, f64) {
    if n < SHOT {
        (60.0 + 2.0 * n as f64, 60.0)
    } else {
        (250.0, 60.0)
    }
}
/// How far its middle is from the picture's, in project pixels.
fn off(n: i64) -> f64 {
    ((card(n).0 + CARD.0 / 2.0) / 320.0 - 0.5) * WIDE
}

fn ffmpeg(args: &[&str]) {
    let ok = std::process::Command::new(ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)"))
        .args(["-nostdin", "-y", "-loglevel", "error"])
        .args(args)
        .status()
        .unwrap();
    assert!(ok.success(), "{args:?}");
}

struct Project {
    core: Core,
    models: Arc<Models>,
    engine: Arc<ScriptedEngine>,
    seq: String,
    asset: String,
}

/// The file as clip `c` of 120 frames, filling a frame of 1080x1920.
async fn setup() -> Project {
    let engine = ScriptedEngine::new();
    let (core, models) = core_with(engine.clone(), Arc::new(Hub)).await;
    let dir = core.tmp.path().join("내 영상").join("세로 100%");
    let c = (core.post(
        "/api/project/create",
        json!({ "dir": dir, "name": "Reframe" }),
    ))
    .await;
    assert_eq!(c.status, 200, "{}", c.text());
    let seq = c.json()["project"]["mainSequence"]
        .as_str()
        .unwrap()
        .to_string();
    let media = dir.join("generated").join("v");
    std::fs::create_dir_all(&media).unwrap();
    let file = media.join("두 장면.mp4");
    // overlay counts its frames from 1.
    let shots = format!(
        "[0]loop=-1:1,setpts=N/30/TB[wall];[1]loop=-1:1,setpts=N/30/TB,split[a][b];[2]loop=-1:1,setpts=N/30/TB[place];\
         [wall][a]overlay=x='60+2*(n-1)':y=60,trim=end_frame={SHOT}[one];[place][b]overlay=x=250:y=60,trim=end_frame={SHOT}[two];\
         [one][two]concat=n=2:v=1:a=0,format=yuv420p"
    );
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=320x180:r=30:d=0.03",
        "-f",
        "lavfi",
        "-i",
        "mandelbrot=s=40x60:r=30:start_scale=0.3,trim=end_frame=1",
        "-f",
        "lavfi",
        "-i",
        "smptebars=s=320x180:r=30:d=0.03",
        "-filter_complex",
        &shots,
        "-c:v",
        "mpeg4",
        "-q:v",
        "2",
        file.to_str().unwrap(),
    ]);
    let imp = (core.post(
        "/api/import",
        json!({ "paths": ["generated/v/두 장면.mp4"] }),
    ))
    .await;
    assert_eq!(imp.status, 200, "{}", imp.text());
    let asset = imp.json()["assets"][0]["id"].as_str().unwrap().to_string();
    let p = Project {
        core,
        models,
        engine,
        seq,
        asset,
    };
    let v1 = p.video_track().await;
    p.ops(json!([
        { "op": "addItem", "sequence": p.seq, "track": v1, "item": p.clip("c", 0, 120) },
        { "op": "setProject", "patch": { "width": 1080, "height": 1920 } },
    ]))
    .await;
    let t = p.item("c").await["transform"].clone();
    assert!(
        (t["scale"].as_f64().unwrap() * 1080.0 - WIDE).abs() < 0.1,
        "{t}"
    );
    p
}

impl Project {
    fn clip(&self, id: &str, start: i64, out: i64) -> Value {
        json!({ "id": id, "type": "clip", "start": start, "asset": self.asset, "in": 0, "out": out, "volumeDb": 0, "transform": transform() })
    }
    async fn video_track(&self) -> Value {
        let s = self.sequence().await;
        (s["tracks"].as_array().unwrap().iter())
            .find(|t| t["kind"] == "video")
            .unwrap()["id"]
            .clone()
    }
    async fn sequence(&self) -> Value {
        (self.core.get(&format!("/api/sequence/{}", self.seq)))
            .await
            .json()
    }
    async fn item(&self, id: &str) -> Value {
        let s = self.sequence().await;
        items_of(&s).into_iter().find(|i| i["id"] == id).unwrap()
    }
    async fn ops(&self, ops: Value) {
        let r = (self
            .core
            .post("/api/ops", json!({ "actor": human(), "ops": ops })))
        .await;
        assert_eq!(r.status, 200, "{}", r.text());
    }
    async fn ask(&self, more: Value) -> Resp {
        let mut b = json!({ "sequence": self.seq, "actor": human() });
        for (k, v) in more.as_object().unwrap() {
            b[k] = v.clone();
        }
        self.core.post("/api/track/reframe", b).await
    }
    async fn done(&self, more: Value) -> Value {
        let r = self.ask(more).await;
        assert_eq!(r.status, 200, "{}", r.text());
        job_done(&self.core, r.json()["id"].as_str().unwrap()).await
    }
    async fn undo(&self, j: &Value) {
        let undo = json!({ "entryId": j["result"]["entryId"], "actor": human() });
        let u = self.core.post("/api/undo", undo).await;
        assert_eq!(u.status, 200, "{}", u.text());
    }
    /// A shipped recipe, installed as far as the core can tell.
    fn installed(&self, id: &str) {
        let home = &self.models.paths.home;
        let dir = home.join("shipped-recipes").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let recipe = repo_root().join("recipes").join(id).join("recipe.json");
        std::fs::copy(recipe, dir.join("recipe.json")).unwrap();
        let paths = &self.models.paths;
        for (file, text) in [(paths.python(), ""), (paths.marker(id), "{}")] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
    }
    /// Both models. `found`: what the finder sees on a frame of the file besides the card. What they were asked is kept.
    fn models(&self, found: fn(i64) -> Vec<[f64; 4]>) -> Arc<Mutex<Vec<Value>>> {
        self.installed("grounding-dino-tiny");
        self.installed("sam2-hiera-large");
        let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
        let log = asked.clone();
        *self.engine.reply.lock().unwrap() = Arc::new(move |_, job| {
            let i = &job["inputs"];
            log.lock().unwrap().push(i.clone());
            let out = PathBuf::from(job["out"].as_str().unwrap());
            let picture = |n: u64| {
                let p = PathBuf::from(i["pictures"].as_str().unwrap());
                assert!(p.join(format!("{:05}.jpg", n + 1)).is_file(), "picture {n}");
                n as i64 * 3
            };
            if let Some(look) = i["look"].as_array() {
                let all: Vec<Value> = (look.iter())
                    .map(|n| {
                        let f = picture(n.as_u64().unwrap());
                        let (x, y) = card(f);
                        let mut boxes = vec![[x, y, x + CARD.0, y + CARD.1]];
                        boxes.extend(found(f));
                        let objects: Vec<Value> = (boxes.iter())
                            .filter(|b| b[2] > b[0])
                            .map(|b| json!({ "label": "person", "score": 0.9, "box": b }))
                            .collect();
                        json!({ "picture": n, "width": 320, "height": 180, "objects": objects })
                    })
                    .collect();
                return (
                    vec![json!({ "result": { "kind": "objects", "found": all } })],
                    0,
                );
            }
            let mask = out.join("mask");
            std::fs::create_dir_all(&mask).unwrap();
            for p in i["parts"].as_array().unwrap() {
                let n = |k: &str| p[k].as_u64().unwrap();
                let (from, to) = (n("from"), n("to"));
                picture(to - 1);
                assert!((from..to).contains(&n("at")), "{p}");
                let x = |k: u64| card(k as i64 * 3).0;
                let goes = format!(
                    "color=black:s=320x180:r=30[w];color=white:s=40x60:r=30[c];[w][c]overlay=x='{}+{}*(n-1)':y=60,format=gray",
                    x(from),
                    x(from + 1) - x(from)
                );
                ffmpeg(&[
                    "-f",
                    "lavfi",
                    "-i",
                    &goes,
                    "-frames:v",
                    &(to - from).to_string(),
                    "-start_number",
                    &(from + 1).to_string(),
                    &format!("{}/%05d.png", mask.to_str().unwrap().replace('%', "%%")),
                ]);
            }
            (
                vec![json!({ "result": { "kind": "mask", "frames": "mask/%05d.png" } })],
                0,
            )
        });
        asked
    }
}

fn keyed(k: &Value) -> ovs_project::Keyed {
    serde_json::from_value(k.clone()).unwrap()
}

/// How far they may get from the frame's middle: its zone (an eighth), what the soft start and end of a move add at a
/// quick walk, and the last two frames of a shot, which no picture is taken of.
const NEAR: f64 = 1080.0 / 5.0;

/// The card stays near the frame's middle on source frames `of`, as far
/// as the picture reaches.
fn stays(x: &Value, of: std::ops::Range<i64>) {
    let x = keyed(x);
    for n in of {
        let at = x.at(n as f64);
        assert!(at.abs() <= REACH + 0.5, "an edge shows at {n}: {at}");
        let from_middle = (off(n) + at).abs();
        let edge = REACH - at.abs() < 1.0;
        assert!(edge || from_middle < NEAR, "at {n}: {from_middle}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn someone_found_by_words_stays_in_the_frame_through_a_cut() {
    let p = setup().await;
    // OVS brings no model: it says which is missing, first the finder.
    let r = p.ask(json!({ "items": ["c"] })).await;
    assert_eq!(
        (
            r.status,
            &r.json()["error"]["code"],
            &r.json()["error"]["item"]
        ),
        (409, &json!("NeedsModel"), &json!("grounding-dino-tiny")),
        "{}",
        r.text()
    );
    let asked = p.models(|_| vec![]);
    let was = p.item("c").await["transform"].clone();
    let j = p.done(json!({ "items": ["c"] })).await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(
        (&j["kind"], &j["subject"]),
        (&json!("reframe"), &json!("두 장면.mp4")),
        "{j}"
    );

    // Each model once, and each shot a part of its own.
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!(asked[0]["query"], "person");
    let parts: Vec<(u64, u64)> = (asked[1]["parts"].as_array().unwrap().iter())
        .map(|p| (p["from"].as_u64().unwrap(), p["to"].as_u64().unwrap()))
        .collect();
    assert_eq!(parts, [(0, 20), (20, 40)]);

    let t = p.item("c").await["transform"].clone();
    stays(&t["x"], 0..120);
    // The frame cuts with the picture: nothing slides over it.
    let x = keyed(&t["x"]);
    assert!((x.at(59.9) - x.at(59.0)).abs() < 1e-9, "{t}");
    assert!((x.at(60.0) - x.at(59.0)).abs() > 100.0, "{t}");
    // It rests on the one who stands, and its size and height stay as they were.
    assert_eq!(x.at(60.0), x.at(119.0));
    assert_eq!((&t["scale"], &t["y"]), (&was["scale"], &was["y"]), "{t}");
    assert!(x.key_frames().len() < 20, "{t}");
    let shots = j["result"]["shots"].as_array().unwrap().clone();
    assert_eq!(shots.len(), 2, "{j}");
    assert_eq!(
        (&shots[0]["did"], &shots[0]["fromSec"], &shots[0]["toSec"]),
        (&json!("followed"), &json!(0.0), &json!(2.0)),
        "{j}"
    );
    assert!(
        shots
            .iter()
            .all(|s| s.get("apart").is_none() && s.get("unseen").is_none()),
        "{j}"
    );
    // One edit, so one undo.
    p.undo(&j).await;
    assert_eq!(p.item("c").await["transform"], was);
}

#[tokio::test(flavor = "multi_thread")]
async fn every_clip_that_reaches_over_is_done_in_one_edit() {
    let p = setup().await;
    let asked = p.models(|_| vec![]);
    let v1 = p.video_track().await;
    // One played twice as fast, one backwards; one shown whole, which is left alone.
    let mut fast = p.clip("fast", 120, 120);
    let mut back = p.clip("back", 180, 120);
    for (c, speed, len) in [(&mut fast, 2.0, 60), (&mut back, -1.0, 120)] {
        c["speed"] = json!(speed);
        c["speedFrom"] = json!(if speed < 0.0 { 120 } else { 0 });
        c["duration"] = json!(len);
        c["transform"]["scale"] = json!(WIDE / 1080.0);
    }
    p.ops(json!([
        { "op": "addItem", "sequence": p.seq, "track": v1, "item": fast },
        { "op": "addItem", "sequence": p.seq, "track": v1, "item": back },
        { "op": "addItem", "sequence": p.seq, "track": v1, "item": p.clip("small", 300, 60) },
    ]))
    .await;
    let small = p.item("small").await;
    let j = p.done(json!({})).await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(asked.lock().unwrap().len(), 2, "each model is loaded once");
    let item = |id: &str| {
        let shots = j["result"]["shots"].as_array().unwrap();
        shots.iter().filter(|s| s["item"] == id).count()
    };
    assert_eq!(
        (item("c"), item("fast"), item("back"), item("small")),
        (2, 2, 2, 0),
        "{j}"
    );
    assert_eq!(p.item("small").await, small);
    for id in ["c", "fast", "back"] {
        let i: ovs_project::ClipItem = {
            let mut v = p.item(id).await;
            v.as_object_mut().unwrap().remove("type");
            serde_json::from_value(v).unwrap()
        };
        for t in 0..i.len() {
            let n = i.shown_frame_at(t);
            let x = i.transform.x.at(ovs_project::clip_key_frame(&i, t) as f64);
            let from_middle = (off(n) + x).abs();
            assert!(x.abs() <= REACH + 0.5, "{id} at {t}: {x}");
            assert!(
                // Twice as fast on the screen, and a move starts as softly there.
                REACH - x.abs() < 1.0 || from_middle < NEAR * 1.25,
                "{id} at {t}: {from_middle}"
            );
        }
    }
    p.undo(&j).await;
    assert_eq!(p.item("fast").await["transform"]["x"], json!(0));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_pointed_at_is_followed_through_its_shot_alone() {
    let p = setup().await;
    // In the second shot the card is outside the frame: it is pointed at on the whole picture. Without a model.
    let point = json!({ "x": (250.0 + 20.0) / 320.0, "y": 0.5 });
    let ask = json!({ "items": ["c"], "point": point, "onPicture": true, "method": "area", "atSec": 3.0 });
    let j = p.done(ask).await;
    assert_eq!(j["state"], "done", "{j}");
    let t = p.item("c").await["transform"].clone();
    let x = keyed(&t["x"]);
    assert_eq!(
        (x.at(0.0), x.at(59.0), x.at(59.9)),
        (0.0, 0.0, 0.0),
        "the first shot stays: {t}"
    );
    // As near the frame's middle as the picture reaches.
    assert!((x.at(60.0) + REACH).abs() < 1.0, "{t}");
    p.undo(&j).await;

    // With one, in the first shot, by a box on the frame at the moment the card is in its middle.
    let asked = p.models(|_| vec![]);
    let at = 34;
    let from = (off(at) - 100.0) / 1080.0 + 0.5;
    let ask = json!({ "items": ["c"], "box": { "x": from, "y": 0.4, "w": 200.0 / 1080.0, "h": 0.3 }, "atSec": at as f64 / 30.0 });
    let j = p.done(ask).await;
    assert_eq!(j["state"], "done", "{j}");
    let t = p.item("c").await["transform"].clone();
    stays(&t["x"], 0..60);
    assert_eq!(keyed(&t["x"]).at(60.0), 0.0, "{t}");
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "nothing is looked for: {asked:?}");
    let part = &asked[0]["parts"][0];
    let b: Vec<f64> = serde_json::from_value(part["box"].clone()).unwrap();
    assert!(
        (b[0] - card(at).0 - 20.0 + 100.0 / WIDE * 320.0).abs() < 0.5,
        "{part}"
    );
}

/// What lies outside the frame is pointed at on the file's own picture.
#[tokio::test(flavor = "multi_thread")]
async fn the_whole_picture_of_a_moment_can_be_looked_at() {
    let p = setup().await;
    let ask = |q: String| {
        let core = &p.core;
        async move { core.get(&format!("/media/source-frame?{q}")).await }
    };
    let a = ask(format!("item=c&sequence={}&at=70", p.seq)).await;
    assert_eq!(a.status, 200, "{}", a.text());
    let b = &a.body;
    assert_eq!(b[..2], [0xff, 0xd8]);
    // The size in the picture's own header: height, then width.
    let sof = b.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
    let n = |i: usize| u16::from_be_bytes([b[sof + i], b[sof + i + 1]]);
    assert_eq!((n(7), n(5)), (320, 180));
    assert_eq!(ask("item=nobody&at=0".into()).await.status, 404);
    // As the file itself (`/media/asset`): it may lie anywhere, so only the studio's own page reads it.
    let core = &p.core;
    let url = format!("/media/source-frame?item=c&at=70&mt={}", core.media_token);
    let own = format!("http://127.0.0.1:{}", core.port);
    for (origin, status) in [
        (own.as_str(), 200),
        ("null", 403),
        ("http://a.localhost", 403),
    ] {
        let r = core.raw("GET", &url, &[("origin", origin)], None).await;
        assert_eq!(r.status, status, "{origin}");
        assert!(
            r.header("access-control-allow-origin").is_none(),
            "{origin}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shot_can_be_shown_whole_and_two_far_apart_are_told() {
    let p = setup().await;
    // Somebody else at the far left of the second shot.
    p.models(|f| {
        if f >= SHOT {
            vec![[4.0, 60.0, 40.0, 120.0]]
        } else {
            vec![]
        }
    });
    let j = p.done(json!({ "items": ["c"] })).await;
    let shots = j["result"]["shots"].as_array().unwrap().clone();
    assert!(shots[0].get("apart").is_none(), "{j}");
    assert!(!shots[1]["apart"].as_array().unwrap().is_empty(), "{j}");
    let followed = p.item("c").await["transform"].clone();
    let tracks = p.sequence().await["tracks"].as_array().unwrap().len();

    // The person's call: that shot whole, itself blurred behind it.
    let j = p
        .done(json!({ "items": ["c"], "whole": "blur", "atSec": 3.0 }))
        .await;
    assert_eq!(
        (&j["state"], &j["result"]["shots"][0]["did"]),
        (&json!("done"), &json!("whole")),
        "{j}"
    );
    let t = p.item("c").await["transform"].clone();
    let (x, scale) = (keyed(&t["x"]), keyed(&t["scale"]));
    assert_eq!((x.at(60.0), x.at(119.0)), (0.0, 0.0), "{t}");
    assert!(
        (scale.at(60.0) - 1.0).abs() < 1e-3 && (scale.at(119.0) - 1.0).abs() < 1e-3,
        "{t}"
    );
    // The other shot is as it was.
    for n in 0..60 {
        let was = (
            keyed(&followed["x"]).at(n as f64),
            keyed(&followed["scale"]).at(n as f64),
        );
        assert!((x.at(n as f64) - was.0).abs() < 0.02, "x at {n}: {t}");
        assert!(
            (scale.at(n as f64) - was.1).abs() < 1e-3,
            "scale at {n}: {t}"
        );
    }
    let s = p.sequence().await;
    let all = s["tracks"].as_array().unwrap();
    assert_eq!(all.len(), tracks + 2, "{s}");
    let of = all
        .iter()
        .position(|t| {
            t["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["id"] == "c")
        })
        .unwrap();
    let (under, blur) = (&all[of - 2]["items"][0], &all[of - 1]["items"][0]);
    assert_eq!(
        (&under["asset"], &under["audio"]),
        (&json!(p.asset), &json!(false)),
        "{s}"
    );
    assert!(
        under["transform"]["scale"].as_f64().unwrap() > WIDE / 1080.0,
        "{s}"
    );
    assert_eq!(
        (&blur["type"], &blur["duration"]),
        (&json!("blur"), &json!(120)),
        "{s}"
    );
    let r = &blur["region"];
    let n = |k: &str| r[k].as_f64().unwrap();
    assert!(
        n("x") < 0.0 && n("x") + n("w") > 1080.0 && n("y") < 0.0 && n("y") + n("h") > 1920.0,
        "{r}"
    );
    // The other shot too: the background is there already.
    let j = p
        .done(json!({ "items": ["c"], "whole": "blur", "atSec": 0.5 }))
        .await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(
        p.sequence().await["tracks"].as_array().unwrap().len(),
        tracks + 2
    );
    // And back: following enlarges it again until it fills the frame.
    let j = p.done(json!({ "items": ["c"] })).await;
    assert_eq!(j["state"], "done", "{j}");
    let t = p.item("c").await["transform"].clone();
    stays(&t["x"], 0..120);
    assert!(
        (keyed(&t["scale"]).at(80.0) - WIDE / 1080.0).abs() < 2e-3,
        "{t}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_done_is_said() {
    let p = setup().await;
    let code = |r: Resp| {
        (
            r.status,
            r.json()["error"]["code"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
        )
    };
    let both = json!({ "items": ["c"], "find": "dog", "whole": "bars" });
    assert_eq!(code(p.ask(both).await).0, 400);
    let nowhere =
        json!({ "items": ["c"], "point": { "x": 0.5, "y": 0.5 }, "method": "area", "atSec": 9.0 });
    assert_eq!(code(p.ask(nowhere).await), (409, "NotThere".into()));
    // Nobody in any shot: nothing is changed.
    p.models(|_| vec![]);
    *p.engine.reply.lock().unwrap() = Arc::new(|_, _| {
        (
            vec![json!({ "result": { "kind": "objects", "found": [] } })],
            0,
        )
    });
    let was = p.item("c").await;
    let j = p.done(json!({ "items": ["c"] })).await;
    assert_eq!(
        (&j["state"], &j["errorCode"]),
        (&json!("failed"), &json!("NobodyFound")),
        "{j}"
    );
    assert_eq!(p.item("c").await, was);
    // A turned clip; and a timeline on which nothing reaches over the frame.
    p.ops(json!([{ "op": "setItem", "sequence": p.seq, "item": "c", "patch": { "transform": { "rotation": 5 } } }])).await;
    assert_eq!(
        code(p.ask(json!({ "items": ["c"], "whole": "bars" })).await),
        (409, "Turned".into())
    );
    assert_eq!(
        code(p.ask(json!({ "whole": "bars" })).await),
        (409, "NothingOver".into())
    );
}

/// Without a timeline named it is the open one, in that one's own shape.
#[tokio::test(flavor = "multi_thread")]
async fn the_open_timeline_is_meant_and_its_own_size_counts() {
    let p = setup().await;
    let make = json!({ "do": "duplicate", "timeline": p.seq, "name": "1:1", "width": 1080, "height": 1080, "actor": human() });
    let r = p.core.post("/api/timelines", make).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let square = r.json()["timeline"].as_str().unwrap().to_string();
    let open = json!({ "do": "open", "timeline": square });
    assert_eq!(p.core.post("/api/timelines", open).await.status, 200);
    let was = p.item("c").await;

    p.models(|_| vec![]);
    let r = (p.core)
        .post(
            "/api/track/reframe",
            json!({ "find": "person", "actor": human() }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = job_done(&p.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let s = (p.core.get(&format!("/api/sequence/{square}")))
        .await
        .json();
    let c = items_of(&s)
        .into_iter()
        .find(|i| i["type"] == "clip")
        .unwrap();
    // The picture is 1920 wide there; in the second shot the card stands 660 px from its middle, and 420 can be moved.
    let x = keyed(&c["transform"]["x"]);
    assert!((x.at(90.0) + 420.0).abs() < 1.0, "{c}");
    assert_eq!(p.item("c").await, was, "the other timeline stays");
}

/// An agent need not wait for the job before it ends its run: what was asked is done all the same, outside the run.
#[tokio::test(flavor = "multi_thread")]
async fn a_clip_is_reframed_after_the_run_it_was_asked_in() {
    let p = setup().await;
    p.models(|_| vec![]);
    let was = p.item("c").await;
    let run = p.core.run_of(agent()).await;
    let held = p.core.hold_the_queue().await;
    let r = p
        .ask(json!({ "find": "person", "actor": agent(), "runId": run }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    p.core.end_run(&run).await;
    held.let_go();
    let j = job_done(&p.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    assert_ne!(p.item("c").await["transform"], was["transform"]);
}
