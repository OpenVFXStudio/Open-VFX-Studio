//! `/api/track/follow`: a card going over a still wall is followed, and what is pinned to it (a clip, a drawn mask) gets
//! plain keys. Follow area measures the picture itself; Follow object asks the person's models, here scripted ones: one
//! that outlines a box, and a tracker the agent wrote that knows how the card goes.
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use ovs_core::models::Models;
use serde_json::{Value, json};

use crate::agent_models::{Hub, ScriptedEngine, agent_actor, approve_first, core_with, job_done};
use crate::common::*;

/// The card's left top on a frame, and its size, in a 320x180 picture.
fn card(n: i64) -> (i64, i64) {
    (40 + 4 * n, 50 + n)
}
const CARD: (i64, i64) = (80, 60);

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
}

/// 30 frames of the card as clip `c`, a small clip `p` over it, and a plain grey clip `g` after them.
async fn setup() -> Project {
    let engine = ScriptedEngine::new();
    let (core, models) = core_with(engine.clone(), Arc::new(Hub)).await;
    // The recipe that outlines, installed as far as the core can tell.
    let sam = models
        .paths
        .home
        .join("shipped-recipes")
        .join("sam2-hiera-large");
    std::fs::create_dir_all(&sam).unwrap();
    std::fs::copy(
        repo_root().join("recipes/sam2-hiera-large/recipe.json"),
        sam.join("recipe.json"),
    )
    .unwrap();
    let dir = core.tmp.path().join("내 영상").join("따라가기 follow");
    let c = core
        .post(
            "/api/project/create",
            json!({ "dir": dir, "name": "Follow" }),
        )
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    let seq = c.json()["project"]["mainSequence"]
        .as_str()
        .unwrap()
        .to_string();
    let media = dir.join("generated").join("v");
    std::fs::create_dir_all(&media).unwrap();
    let (x, y) = card(0);
    let moving = format!(
        "[0]loop=-1:1,setpts=N/30/TB[wall];[1]loop=-1:1,setpts=N/30/TB[face];[wall][face]overlay=x='{x}+4*n':y='{y}+n':format=gbrp"
    );
    let file = media.join("카드 card.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=320x180:r=30:d=0.03",
        "-f",
        "lavfi",
        "-i",
        "mandelbrot=s=80x60:r=30:start_scale=0.3,trim=end_frame=1",
        "-filter_complex",
        &moving,
        "-frames:v",
        "30",
        "-c:v",
        "mpeg4",
        "-q:v",
        "2",
        "-pix_fmt",
        "yuv420p",
        file.to_str().unwrap(),
    ]);
    let plain = media.join("grey.mp4");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=gray:s=320x180:r=30",
        "-frames:v",
        "30",
        "-c:v",
        "mpeg4",
        plain.to_str().unwrap(),
    ]);
    let imp = core
        .post(
            "/api/import",
            json!({ "paths": ["generated/v/카드 card.mp4", "generated/v/grey.mp4"] }),
        )
        .await;
    assert_eq!(imp.status, 200, "{}", imp.text());
    let imp = imp.json();
    let id = |k: usize| imp["assets"][k]["id"].clone();
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    let v1 = (s["tracks"].as_array().unwrap().iter())
        .find(|t| t["kind"] == "video")
        .unwrap()["id"]
        .clone();
    let clip = |name: &str, asset: Value, start: i64, scale: f64| {
        let mut t = transform();
        t["scale"] = json!(scale);
        json!({ "id": name, "type": "clip", "start": start, "asset": asset, "in": 0, "out": 30, "volumeDb": 0, "transform": t })
    };
    let ops = json!({ "actor": human(), "ops": [
        { "op": "addTrack", "sequence": seq, "id": "over", "kind": "video", "name": "V9" },
        { "op": "addItem", "sequence": seq, "track": v1, "item": clip("c", id(0), 0, 1.0) },
        { "op": "addItem", "sequence": seq, "track": v1, "item": clip("g", id(1), 60, 1.0) },
        { "op": "addItem", "sequence": seq, "track": "over", "item": clip("p", id(1), 0, 0.2) },
    ] });
    let r = core.post("/api/ops", ops).await;
    assert_eq!(r.status, 200, "{}", r.text());
    Project {
        core,
        models,
        engine,
        seq,
    }
}

impl Project {
    async fn follow(&self, more: Value) -> Resp {
        let mut b = json!({ "sequence": self.seq, "actor": human() });
        for (k, v) in more.as_object().unwrap() {
            b[k] = v.clone();
        }
        self.core.post("/api/track/follow", b).await
    }
    async fn done(&self, more: Value) -> Value {
        let r = self.follow(more).await;
        assert_eq!(r.status, 200, "{}", r.text());
        job_done(&self.core, r.json()["id"].as_str().unwrap()).await
    }
    async fn item(&self, id: &str) -> Value {
        let s = self
            .core
            .get(&format!("/api/sequence/{}", self.seq))
            .await
            .json();
        items_of(&s).into_iter().find(|i| i["id"] == id).unwrap()
    }
}

/// The box around the card on frame `n`, 0..1 of the frame.
fn around(n: i64) -> Value {
    let (x, y) = card(n);
    json!({ "x": x as f64 / 320.0, "y": y as f64 / 180.0, "w": CARD.0 as f64 / 320.0, "h": CARD.1 as f64 / 180.0 })
}

fn at(k: &Value, f: i64) -> f64 {
    let k: ovs_project::Keyed = serde_json::from_value(k.clone()).unwrap();
    k.at(f as f64)
}

/// The project's picture is 1920 wide, the source 320: six project pixels to one of the file's.
fn goes_with_the_card(x: &Value, y: &Value) {
    let (x0, y0) = (at(x, 10), at(y, 10));
    for n in [2, 6, 15, 24] {
        let d = (n - 10) as f64;
        assert!((at(x, n) - x0 - 24.0 * d).abs() < 4.0, "x at {n}: {x}");
        assert!((at(y, n) - y0 - 6.0 * d).abs() < 4.0, "y at {n}: {y}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_area_is_followed_and_what_is_pinned_gets_keys_in_one_edit() {
    let p = setup().await;
    let ask = json!({ "item": "p", "box": around(10), "method": "area", "atSec": 10.0 / 30.0 });
    let j = p.done(ask).await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(
        (&j["result"]["clip"], &j["result"]["method"]),
        (&json!("c"), &json!("area")),
        "{j}"
    );
    assert_eq!(j["subject"], "카드 card.mp4", "{j}");
    let t = p.item("p").await["transform"].clone();
    // On the frame pointed at it stands where it stood.
    assert!(
        at(&t["x"], 10).abs() < 0.6 && at(&t["y"], 10).abs() < 0.6,
        "{t}"
    );
    goes_with_the_card(&t["x"], &t["y"]);
    // Only its place was asked for; a straight way has few keys.
    assert_eq!(t["scale"], json!(0.2), "{t}");
    assert!(j["result"]["keys"].as_u64().unwrap() < 24, "{j}");
    // The card stays in the picture, so it is followed to the end.
    let to = j["result"]["toSec"].as_f64().unwrap();
    assert!(to > 0.99 && j["result"].get("lost").is_none(), "{j}");
    // One edit, so one undo.
    let undo = json!({ "entryId": j["result"]["entryId"], "actor": human() });
    let u = p.core.post("/api/undo", undo).await;
    assert_eq!(u.status, 200, "{}", u.text());
    assert_eq!(p.item("p").await["transform"]["x"], json!(0));

    // A mask drawn on the clip follows what is under it, with no box given.
    let (x, y) = card(10);
    let (mx, my) = ((x + 40 - 160) * 6, (y + 30 - 90) * 6);
    let shape = json!({ "id": "m", "kind": "rect", "x": mx, "y": my, "w": 480, "h": 360 });
    let set = json!({ "actor": human(), "ops": [{ "op": "setItem", "sequence": p.seq, "item": "c", "patch": { "shapes": [shape] } }] });
    assert_eq!(p.core.post("/api/ops", set).await.status, 200);
    let j = p
        .done(json!({ "item": "c", "shape": "m", "method": "area", "atSec": 10.0 / 30.0 }))
        .await;
    assert_eq!(j["state"], "done", "{j}");
    let s = p.item("c").await["shapes"][0].clone();
    assert_eq!((&s["w"], &s["h"]), (&json!(480), &json!(360)), "{s}");
    goes_with_the_card(&s["x"], &s["y"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_followed_is_said() {
    let p = setup().await;
    // No clip with a picture under it at that time; a clip cannot be pinned to itself; nothing pointed at.
    let r = p
        .follow(json!({ "item": "p", "box": around(10), "method": "area", "atSec": 1.8 }))
        .await;
    assert_eq!(
        (r.status, &r.json()["error"]["code"]),
        (409, &json!("NotThere")),
        "{}",
        r.text()
    );
    let r = p
        .follow(
            json!({ "item": "p", "clip": "p", "box": around(10), "method": "area", "atSec": 0.3 }),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = p
        .follow(json!({ "item": "p", "method": "area", "atSec": 0.3 }))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    // One grey has nothing to hold on to.
    let set = json!({ "actor": human(), "ops": [{ "op": "moveItem", "sequence": p.seq, "item": "p", "track": "over", "start": 60 }] });
    assert_eq!(p.core.post("/api/ops", set).await.status, 200);
    let j = p
        .done(json!({ "item": "p", "box": around(10), "method": "area", "atSec": 2.3 }))
        .await;
    assert_eq!(
        (&j["state"], &j["errorCode"]),
        (&json!("failed"), &json!("NothingToHold")),
        "{j}"
    );
    // The drive with the models is away: that is said, not that a model is missing.
    let object = json!({ "item": "p", "box": around(10), "method": "object", "atSec": 2.3 });
    let r = p.follow(object.clone()).await.json();
    assert_eq!(r["error"]["code"], "NeedsModel", "{r}");
    let home = &p.models.paths.home;
    crate::model_folder::note(home, &home.join("gone"), "a1");
    let r = p.follow(object).await.json();
    assert_eq!(r["error"]["code"], "ModelsAway", "{r}");
}

const ADAPTER: &str = "def generate(inputs, out, report):\n    return {\"kind\": \"points\", \"files\": [\"points.json\"]}\n";

fn tracker() -> Value {
    json!({
        "id": "trail", "name": "Trail", "kind": "points", "capabilities": ["track-points"],
        "summary": "Follows points through a video.", "vramGb": 2,
        "python": { "packages": [], "torch": false },
        "files": [{ "repo": "facebook/musicgen-small", "allow": ["model.safetensors"] }],
        "inputs": [
            { "id": "video", "type": "asset", "label": "Video", "required": true, "accepts": ["video"] },
            { "id": "points", "type": "text", "label": "Points", "required": true },
            { "id": "atFrame", "type": "integer", "label": "Frame", "required": true },
        ],
        "output": "points",
        "guide": "Points in, points out, no settings to choose. Source: https://huggingface.co/facebook/musicgen-small"
    })
}

/// The engine as both models. `goes`: how far a point goes in a frame of the clip, in the video's pixels.
fn plays(engine: &ScriptedEngine, goes: (f64, f64)) -> Arc<Mutex<Vec<Value>>> {
    let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
    let log = asked.clone();
    *engine.reply.lock().unwrap() = Arc::new(move |_, job| {
        log.lock().unwrap().push(job["inputs"].clone());
        let out = PathBuf::from(job["out"].as_str().unwrap());
        let i = &job["inputs"];
        if i["source"].is_object() {
            assert!(PathBuf::from(i["source"]["path"].as_str().unwrap()).is_file());
            let b: Vec<f64> = (i["box"].as_str().unwrap().split(','))
                .map(|v| v.parse().unwrap())
                .collect();
            let fill = format!(
                "color=black:s=320x180,drawbox=x={}:y={}:w={}:h={}:c=white:t=fill",
                b[0] * 320.0,
                b[1] * 180.0,
                b[2] * 320.0,
                b[3] * 180.0
            );
            ffmpeg(&[
                "-f",
                "lavfi",
                "-i",
                &fill,
                "-frames:v",
                "1",
                out.join("mask.png").to_str().unwrap(),
            ]);
            return (
                vec![json!({ "result": { "kind": "image", "files": ["mask.png"] } })],
                0,
            );
        }
        let video = PathBuf::from(i["video"]["path"].as_str().unwrap());
        assert!(video.is_file());
        // OVS's own try picture is 32 frames of a card that goes 3 and 2 a frame; the clip has 30.
        let own = video.parent().unwrap().ends_with("try");
        let (n, (dx, dy)) = if own { (32, (3.0, 2.0)) } else { (30, goes) };
        let start: Vec<(f64, f64)> = serde_json::from_str(i["points"].as_str().unwrap()).unwrap();
        let at = i["atFrame"].as_f64().unwrap();
        let frames: Vec<Value> = (0..n)
            .map(|k| {
                let d = f64::from(k) - at;
                json!(
                    start
                        .iter()
                        .map(|p| json!([p.0 + dx * d, p.1 + dy * d, true]))
                        .collect::<Vec<_>>()
                )
            })
            .collect();
        std::fs::write(
            out.join("points.json"),
            json!({ "points": frames }).to_string(),
        )
        .unwrap();
        (
            vec![json!({ "result": { "kind": "points", "files": ["points.json"] } })],
            0,
        )
    });
    asked
}

#[tokio::test(flavor = "multi_thread")]
async fn an_object_is_followed_by_the_models_the_person_brought() {
    let p = setup().await;
    let asked = plays(&p.engine, (4.0, 1.0));
    let ask = json!({ "item": "p", "box": around(10), "atSec": 10.0 / 30.0, "size": true });
    // OVS brings none: it says which job needs one, and downloads nothing.
    let r = p.follow(ask.clone()).await;
    assert_eq!(
        (r.status, &r.json()["error"]["code"]),
        (409, &json!("NeedsModel")),
        "{}",
        r.text()
    );
    assert!(
        r.text().contains("track-points") && !r.text().contains("AllTracker"),
        "{}",
        r.text()
    );
    assert!(asked.lock().unwrap().is_empty());

    let body = json!({ "recipe": tracker(), "adapter": ADAPTER, "example": {}, "notes": { "leavesOut": [] }, "actor": agent_actor() });
    let r = p.core.post("/api/models/agent", body).await;
    assert_eq!(r.json()["error"]["code"], "NeedsApproval", "{}", r.text());
    let j = approve_first(&p.core).await;
    assert_eq!(j["result"]["works"], true, "{j}");
    assert!(
        j["result"]["output"]["offPx"].as_f64().unwrap() < 0.5,
        "{j}"
    );

    // The outline has no model yet: that one is named.
    let r = p.follow(ask.clone()).await;
    assert_eq!(
        (r.status, &r.json()["error"]["item"]),
        (409, &json!("sam2-hiera-large")),
        "{}",
        r.text()
    );
    p.outline_installed();
    asked.lock().unwrap().clear();
    let j = p.done(ask).await;
    assert_eq!(
        (&j["state"], &j["result"]["method"]),
        (&json!("done"), &json!("object")),
        "{j}"
    );
    let t = p.item("p").await["transform"].clone();
    goes_with_the_card(&t["x"], &t["y"]);
    assert!(
        (at(&t["scale"], 25) - 0.2).abs() < 0.002,
        "nothing grew: {t}"
    );
    // Every point it was given lies on the card.
    let asked = asked.lock().unwrap().clone();
    let points: Vec<(f64, f64)> =
        serde_json::from_str(asked[1]["points"].as_str().unwrap()).unwrap();
    let (x, y) = card(10);
    assert!(points.len() >= 12, "{points:?}");
    assert!(points.iter().all(|q| q.0 > x as f64
        && q.1 > y as f64
        && q.0 < (x + 80) as f64
        && q.1 < (y + 60) as f64));
    assert_eq!(asked[1]["atFrame"], json!(10));
    // It makes no media.
    let g = p
        .core
        .post(
            "/api/generate",
            json!({ "model": "trail", "inputs": {}, "actor": human() }),
        )
        .await;
    assert_eq!(g.status, 400, "{}", g.text());
}

/// A recipe for the job keeps its form, and one whose try does not follow is not kept.
#[tokio::test(flavor = "multi_thread")]
async fn a_tracker_that_breaks_the_contract_is_not_taken() {
    let p = setup().await;
    let write = async |recipe: Value| {
        let body = json!({ "recipe": recipe, "adapter": ADAPTER, "example": {}, "notes": { "leavesOut": [] }, "actor": agent_actor() });
        p.core.post("/api/models/agent", body).await
    };
    let mut no_frame = tracker();
    no_frame["inputs"].as_array_mut().unwrap().pop();
    let mut more = tracker();
    (more["inputs"].as_array_mut().unwrap())
        .push(json!({ "id": "grid", "type": "number", "label": "Grid", "required": true }));
    let mut video = tracker();
    (video["output"], video["kind"]) = (json!("video"), json!("video"));
    let mut unnamed = tracker();
    unnamed["capabilities"] = json!([]);
    for (r, says) in [
        (no_frame, "atFrame"),
        (more, "grid"),
        (video, "output"),
        (unnamed, "track-points"),
    ] {
        let a = write(r).await;
        assert_eq!(a.status, 400, "{}", a.text());
        assert!(a.text().contains(says), "{}", a.text());
    }
    // Every point stands still on every frame.
    *p.engine.reply.lock().unwrap() = Arc::new(|_, job| {
        let start: Value = serde_json::from_str(job["inputs"]["points"].as_str().unwrap()).unwrap();
        let one: Vec<Value> = (start.as_array().unwrap().iter())
            .map(|p| json!([p[0], p[1], true]))
            .collect();
        let out = PathBuf::from(job["out"].as_str().unwrap());
        std::fs::write(
            out.join("points.json"),
            json!({ "points": vec![one; 32] }).to_string(),
        )
        .unwrap();
        (
            vec![json!({ "result": { "kind": "points", "files": ["points.json"] } })],
            0,
        )
    });
    assert_eq!(
        write(tracker()).await.json()["error"]["code"],
        "NeedsApproval"
    );
    let j = approve_first(&p.core).await;
    assert_eq!(j["result"]["works"], false, "{j}");
    assert!(
        j["result"]["error"]
            .as_str()
            .unwrap()
            .contains("px from where they went"),
        "{j}"
    );
}

impl Project {
    /// The recipe that outlines counts as installed.
    fn outline_installed(&self) {
        let paths = &self.models.paths;
        for (file, text) in [
            (paths.python(), ""),
            (paths.marker("sam2-hiera-large"), "{}"),
        ] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
    }
}

/// The outline is asked of what a model does, not of the way it runs: one the person's agent wrote (no runner of OVS's)
/// outlines as well, and of two the one installed last. One that cannot be told where the thing is, is not asked.
#[tokio::test(flavor = "multi_thread")]
async fn any_model_that_segments_outlines_an_object() {
    let p = setup().await;
    let outliner = |id: &str, without: &str| {
        let text =
            std::fs::read_to_string(repo_root().join("recipes/sam2-hiera-large/recipe.json"));
        let mut r: Value = serde_json::from_str(&text.unwrap()).unwrap();
        r["id"] = json!(id);
        r.as_object_mut().unwrap().remove("runner");
        (r["inputs"].as_array_mut().unwrap()).retain(|i| i["id"] != without);
        // With a setting of its own.
        (r["inputs"].as_array_mut().unwrap())
            .push(json!({ "id": "detail", "type": "number", "label": "Detail", "default": 3 }));
        let dir = p.models.paths.home.join("shipped-recipes").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("recipe.json"), r.to_string()).unwrap();
        std::fs::write(dir.join("adapter.py"), ADAPTER).unwrap();
        let marker = p.models.paths.marker(id);
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(marker, "{}").unwrap();
    };
    let asked = plays(&p.engine, (4.0, 1.0));
    let body = json!({ "recipe": tracker(), "adapter": ADAPTER, "example": {}, "notes": { "leavesOut": [] }, "actor": agent_actor() });
    p.core.post("/api/models/agent", body).await;
    approve_first(&p.core).await;
    let ask = json!({ "item": "p", "box": around(10), "atSec": 10.0 / 30.0 });
    outliner("only-words", "box");
    let r = p.follow(ask.clone()).await;
    assert_eq!(
        r.json()["error"]["item"],
        "sam2-hiera-large",
        "{}",
        r.text()
    );
    p.outline_installed();
    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
    outliner("my-outliner", "");
    asked.lock().unwrap().clear();
    let j = p.done(ask).await;
    assert_eq!(j["state"], "done", "{j}");
    let t = p.item("p").await["transform"].clone();
    goes_with_the_card(&t["x"], &t["y"]);
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked[0]["detail"], json!(3), "{asked:?}");
}

/// Asked in one project, done while a copy of it is open: the keys wait for their own project.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_following_pins_in_the_project_it_was_asked_in() {
    let p = setup().await;
    let dir = p.core.tmp.path().join("내 영상").join("따라가기 follow");
    let held = p.core.hold_the_queue().await;
    let r = p
        .follow(json!({ "item": "p", "box": around(10), "method": "area", "atSec": 10.0 / 30.0 }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let copy = p.core.open_a_copy(&dir).await;
    let before = p.core.contents().await;
    held.let_go();
    let j = job_done(&p.core, r.json()["id"].as_str().unwrap()).await;
    p.core.waits_for(&j, &dir, &copy, &before).await;
    p.core.lands_in(&dir, &before).await;
    let t = p.item("p").await["transform"].clone();
    goes_with_the_card(&t["x"], &t["y"]);
}

/// An agent need not wait for the job before it ends its run: what was asked is done all the same, outside the run.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_pinned_gets_its_keys_after_the_run_it_was_asked_in() {
    let p = setup().await;
    let run = p.core.run_of(agent()).await;
    let held = p.core.hold_the_queue().await;
    let r = p
        .follow(json!({ "item": "p", "box": around(10), "method": "area", "atSec": 10.0 / 30.0, "actor": agent(), "runId": run }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    p.core.end_run(&run).await;
    held.let_go();
    let j = job_done(&p.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let t = p.item("p").await["transform"].clone();
    goes_with_the_card(&t["x"], &t["y"]);
}
