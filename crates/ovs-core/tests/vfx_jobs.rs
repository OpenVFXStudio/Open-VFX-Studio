//! The VFX tools' jobs `remove-object` and `cut-out`: any model that keeps the contract does them. The models are scripted
//! ones the agent wrote, held to the contract at their try; the clip's pictures go through them in parts, and only what is
//! under the mask changes.
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ovs_core::models::Models;
use serde_json::{Value, json};

use crate::agent_models::{Hub, ScriptedEngine, agent_actor, approve_first, core_with, job_done};
use crate::common::*;

pub(crate) const SIZE: (usize, usize) = (320, 180);
/// What SAM outlines: x, y, w, h.
const THING: (usize, usize, usize, usize) = (100, 60, 60, 60);

pub(crate) fn ffmpeg(args: &[&str], stdin: &[u8]) -> Vec<u8> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut c = Command::new(ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)"))
        .args(["-y", "-loglevel", "error"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let (mut to, bytes) = (c.stdin.take().unwrap(), stdin.to_vec());
    let writes = std::thread::spawn(move || {
        let _ = to.write_all(&bytes);
    });
    let out = c.wait_with_output().unwrap();
    writes.join().unwrap();
    assert!(out.status.success(), "{args:?}");
    out.stdout
}

/// Every picture of a file as RGB.
pub(crate) fn read(file: &Path) -> Vec<u8> {
    let f = file.to_str().unwrap();
    ffmpeg(
        &[
            "-i",
            f,
            "-fps_mode",
            "passthrough",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "-",
        ],
        &[],
    )
}

pub(crate) fn write(file: &Path, (w, h): (usize, usize), rgb: &[u8]) {
    let (s, f) = (format!("{w}x{h}"), file.to_str().unwrap());
    ffmpeg(
        &[
            "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &s, "-r", "30", "-i", "-", "-c:v", "ffv1",
            "-pix_fmt", "bgr0", f,
        ],
        rgb,
    );
}

pub(crate) fn size_of(file: &Path) -> (usize, usize) {
    let p = tokio::task::block_in_place(|| {
        tokio::runtime::Handle::current().block_on(ovs_media::probe(file))
    })
    .unwrap();
    (p.width.unwrap() as usize, p.height.unwrap() as usize)
}

/// How the scripted model answers.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// Paints the wall of OVS's test picture there, and plain green on any other.
    Right,
    Grey,
    Same,
    Backwards,
    Short,
    Small,
    NoFile,
    TwoFiles,
    WrongKind,
    /// A cut-out: this light on every picture, a step lighter each time it is called.
    Light(u8),
}

/// The wall of OVS's test picture (`models::pictures::wall`).
pub(crate) fn wall(x: usize, y: usize) -> [u8; 3] {
    let (u, v) = (x as f32 / 480.0, y as f32 / 320.0);
    [235.0 - 60.0 * u, 20.0 + 70.0 * v, 15.0 + 35.0 * (u + v)].map(|c| c as u8)
}

/// One call of the model: what it got.
#[derive(Clone)]
struct Call {
    model: String,
    frames: usize,
    video: Vec<u8>,
    mask: Vec<u8>,
    inputs: Value,
}

fn answer(way: Way, job: &Value, calls: &Mutex<Vec<Call>>) -> Value {
    let out = PathBuf::from(job["out"].as_str().unwrap());
    let i = &job["inputs"];
    let video = PathBuf::from(i["video"]["path"].as_str().unwrap());
    let (w, h) = size_of(&video);
    let rgb = read(&video);
    let mask = (i["mask"]["path"].as_str()).map(|p| {
        assert_eq!(size_of(Path::new(p)), (w, h));
        read(Path::new(p))
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| p[0])
            .collect::<Vec<u8>>()
    });
    let one = w * h * 3;
    let mask = mask.unwrap_or_default();
    let nth = {
        let mut calls = calls.lock().unwrap();
        calls.push(Call {
            model: job["model"].as_str().unwrap().into(),
            frames: rgb.len() / one,
            video: rgb.clone(),
            mask: mask.clone(),
            inputs: i.clone(),
        });
        calls
            .iter()
            .filter(|c| c.video.len() % (320 * 180 * 3) == 0)
            .count()
    };
    let mut made = rgb.clone();
    for (at, p) in made.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = (at % w, at / w % h);
        let hidden = mask.get(at).is_some_and(|m| *m == 255);
        match way {
            Way::Light(l) => *p = [l.saturating_add(50 * nth as u8); 3],
            Way::Grey if hidden => *p = [128; 3],
            Way::Same => {}
            _ if hidden && (w, h) == (480, 320) => *p = wall(x, y),
            _ if hidden => *p = [0, 255, 0],
            _ => {}
        }
    }
    let mut size = (w, h);
    match way {
        Way::Backwards => made = made.chunks(one).rev().flatten().copied().collect(),
        Way::Short => made.truncate(made.len() - if made.len() > one { one } else { 0 }),
        Way::Small => {
            size = (w / 2, h / 2);
            made = vec![0; one / 4 * (rgb.len() / one)];
        }
        _ => {}
    }
    write(&out.join("made.mkv"), size, &made);
    let files = match way {
        Way::NoFile => json!(["other.mkv"]),
        Way::TwoFiles => json!(["made.mkv", "made.mkv"]),
        _ => json!(["made.mkv"]),
    };
    json!({ "kind": if way == Way::WrongKind { "image" } else { "video" }, "files": files })
}

/// What the scripted engine does for OVS's own runners: SAM's outline (over the first two seconds), LaMa's red, BiRefNet's.
fn shipped(job: &Value) -> Value {
    let i = &job["inputs"];
    let (from, to) = (
        i["fromSec"].as_f64().unwrap_or(0.0),
        i["toSec"].as_f64().unwrap_or(0.0),
    );
    let n = (((to - from) * 30.0).round() as usize).max(1);
    let out = PathBuf::from(job["out"].as_str().unwrap());
    let sam = job["runner"] == "sam-mask";
    let clean = job["runner"] == "inpaint";
    let dir = out.join(if clean { "frames" } else { "mask" });
    std::fs::create_dir_all(&dir).unwrap();
    let (x, y, w, h) = THING;
    let source = if sam {
        format!(
            "color=black:s=320x180:r=30,drawbox=x={x}:y={y}:w={w}:h={h}:c=white:t=fill:enable='lt(n,50)'"
        )
    } else {
        format!(
            "color={}:s=320x180:r=30",
            if clean { "red" } else { "white" }
        )
    };
    let to_files = ovs_media::frame_pattern(&dir, "%05d.png");
    let count = n.to_string();
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            &source,
            "-frames:v",
            &count,
            to_files.to_str().unwrap(),
        ],
        &[],
    );
    let kind = if clean { "video" } else { "mask" };
    let frames = if clean {
        "frames/%05d.png"
    } else {
        "mask/%05d.png"
    };
    json!({ "kind": kind, "frames": frames, "fps": 30, "fromSec": from, "toSec": from + n as f64 / 30.0 })
}

pub(crate) struct Project {
    pub core: Core,
    pub models: Arc<Models>,
    pub engine: Arc<ScriptedEngine>,
    pub seq: String,
    pub dir: PathBuf,
    calls: Arc<Mutex<Vec<Call>>>,
}

/// A clip `c` of source frames 30 to 90 of a file whose picture gets a level lighter every frame. OVS's own recipes are known;
/// none is installed but SAM's.
pub(crate) async fn setup() -> Project {
    let engine = ScriptedEngine::new();
    let (core, models) = core_with(engine.clone(), Arc::new(Hub)).await;
    for id in ["sam2-hiera-large", "big-lama", "birefnet"] {
        let to = models.paths.home.join("shipped-recipes").join(id);
        std::fs::create_dir_all(&to).unwrap();
        let from = repo_root().join("recipes").join(id).join("recipe.json");
        std::fs::copy(from, to.join("recipe.json")).unwrap();
    }
    let dir = core.tmp.path().join("내 영상 100%").join("지우기 remove");
    let c = core
        .post(
            "/api/project/create",
            json!({ "dir": dir, "name": "Remove" }),
        )
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    let seq = c.json()["project"]["mainSequence"]
        .as_str()
        .unwrap()
        .to_string();
    let media = dir.join("media");
    std::fs::create_dir_all(&media).unwrap();
    let mut rgb = Vec::new();
    for n in 0..150u8 {
        rgb.extend(std::iter::repeat_n(40 + n, SIZE.0 * SIZE.1 * 3));
    }
    write(&media.join("밝기 light.mkv"), SIZE, &rgb);
    let sq = core.get(&format!("/api/sequence/{seq}")).await.json();
    let track = (sq["tracks"].as_array().unwrap().iter())
        .find(|t| t["kind"] == "video")
        .unwrap()["id"]
        .clone();
    let ops = json!([
        { "op": "addAsset", "asset": { "id": "a", "path": "media/밝기 light.mkv", "kind": "video", "durationFrames": 150, "srcFps": 30,
            "width": 320, "height": 180, "hasAudio": false, "vfr": false, "proxy": null, "meta": {} } },
        { "op": "addItem", "sequence": seq, "track": track, "item": { "id": "c", "type": "clip", "asset": "a", "start": 0, "in": 30,
            "out": 90, "volumeDb": 0, "transform": { "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 } } }
    ]);
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": ops }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let p = Project {
        core,
        models,
        engine,
        seq,
        dir,
        calls: Arc::default(),
    };
    p.installed("sam2-hiera-large");
    p
}

impl Project {
    /// `id` counts as installed.
    fn installed(&self, id: &str) {
        let paths = &self.models.paths;
        for (file, text) in [(paths.python(), ""), (paths.marker(id), "{}")] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
    }

    fn plays(&self, way: Way) {
        let calls = self.calls.clone();
        *self.engine.reply.lock().unwrap() = Arc::new(move |_, job| {
            let result = if job["runner"].is_string() {
                shipped(job)
            } else {
                answer(way, job, &calls)
            };
            (vec![json!({ "result": result })], 0)
        });
    }

    /// The agent writes a model and the user allows it: its job.
    async fn brings(&self, recipe: Value, way: Way) -> Value {
        self.plays(way);
        let r = self.write(recipe).await;
        if r.status == 200 {
            // The same recipe and code as one that was allowed.
            return job_done(&self.core, r.json()["id"].as_str().unwrap()).await;
        }
        assert_eq!(r.json()["error"]["code"], "NeedsApproval", "{}", r.text());
        approve_first(&self.core).await
    }

    pub async fn write(&self, recipe: Value) -> Resp {
        let adapter = "def generate(inputs, out, report):\n    return {}\n";
        let body = json!({ "recipe": recipe, "adapter": adapter, "example": {}, "notes": { "leavesOut": [] }, "actor": agent_actor() });
        self.core.post("/api/models/agent", body).await
    }

    pub async fn asks(&self, tool: &str, more: Value) -> Resp {
        let mut body = json!({ "item": "c", "sequence": self.seq, "actor": human() });
        for (k, v) in more.as_object().unwrap() {
            body[k] = v.clone();
        }
        self.core.post(&format!("/api/vfx/{tool}"), body).await
    }

    async fn done(&self, tool: &str, more: Value) -> Value {
        self.calls.lock().unwrap().clear();
        let r = self.asks(tool, more).await;
        assert_eq!(r.status, 200, "{}", r.text());
        let j = job_done(&self.core, r.json()["id"].as_str().unwrap()).await;
        assert_eq!(j["state"], "done", "{j}");
        j
    }

    /// Takes the newest edit back.
    /// Takes the last edit back; what OVS notes of a new file by itself (its preview is ready) is none.
    pub async fn undo(&self) {
        let h = self.core.get("/api/history").await.json();
        let own = json!(ovs_core::service::system_actor().name);
        let mut last = h["entries"].as_array().unwrap().iter().rev();
        let e = last.find(|e| e["actor"]["name"] != own).unwrap()["id"].clone();
        let r = self
            .core
            .post("/api/undo", json!({ "entryId": e, "actor": human() }))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
    }

    /// The file of the asset the clip shows, or of its mask.
    pub async fn file(&self, mask: bool) -> PathBuf {
        let sq = self
            .core
            .get(&format!("/api/sequence/{}", self.seq))
            .await
            .json();
        let c = (sq["tracks"].as_array().unwrap().iter())
            .flat_map(|t| t["items"].as_array().unwrap())
            .find(|i| i["id"] == "c")
            .unwrap()
            .clone();
        let id = if mask {
            &c["mask"]["asset"]
        } else {
            &c["asset"]
        };
        let p = self.core.get("/api/project").await.json();
        self.dir.join(
            p["project"]["assets"][id.as_str().unwrap()]["path"]
                .as_str()
                .unwrap(),
        )
    }
}

fn remover(id: &str, most: Option<u32>) -> Value {
    let mut inputs = vec![
        json!({ "id": "video", "type": "asset", "label": "Video", "required": true, "accepts": ["video"] }),
        json!({ "id": "mask", "type": "asset", "label": "Mask", "required": true, "accepts": ["video"] }),
    ];
    if let Some(m) = most {
        inputs.push(json!({ "id": "frames", "type": "integer", "label": "Frames", "required": true, "max": m }));
    }
    json!({
        "id": id, "name": format!("Painter {id}"), "kind": "video", "capabilities": ["remove-object"],
        "summary": "Takes a thing out of a video.", "vramGb": 2,
        "python": { "packages": [], "torch": false },
        "files": [{ "repo": "facebook/musicgen-small", "allow": ["model.safetensors"] }],
        "inputs": inputs, "output": "video",
        "guide": "A video and its mask in, the video without it out; no settings. Source: https://huggingface.co/facebook/musicgen-small"
    })
}

fn cutter(id: &str, most: u32) -> Value {
    let mut r = remover(id, Some(most));
    r["capabilities"] = json!(["cut-out"]);
    r["inputs"].as_array_mut().unwrap().remove(1);
    r
}

fn thing() -> Value {
    json!({ "target": { "box": { "x": 0.3125, "y": 0.3333, "w": 0.1875, "h": 0.3333 } } })
}

fn with(mut a: Value, k: &str, v: &str) -> Value {
    a[k] = json!(v);
    a
}

/// A pixel of a picture in raw frames.
fn at(rgb: &[u8], frame: usize, x: usize, y: usize) -> [u8; 3] {
    let i = (frame * SIZE.0 * SIZE.1 + y * SIZE.0 + x) * 3;
    rgb[i..i + 3].try_into().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_knows_time_paints_a_clip_in_parts() {
    let p = setup().await;
    // None that does it: LaMa is named, as before.
    let r = p.asks("remove-object", thing()).await;
    assert_eq!(
        (r.status, &r.json()["error"]["item"]),
        (409, &json!("big-lama")),
        "{}",
        r.text()
    );

    let j = p.brings(remover("painter", Some(40)), Way::Right).await;
    assert_eq!(j["result"]["works"], true, "{j}");
    let off = &j["result"]["output"];
    assert!(
        off["offUnder"].as_f64().unwrap() < 3.0 && off["offElsewhere"].as_f64().unwrap() < 3.0,
        "{j}"
    );
    let tries: Vec<usize> = p.calls.lock().unwrap().iter().map(|c| c.frames).collect();
    assert_eq!(tries, [30, 1], "a moving picture and a single one");

    let j = p.done("remove-object", thing()).await;
    assert_eq!(j["result"]["applied"], true, "{j}");
    assert_eq!(
        j["result"]["model"],
        json!({ "id": "painter", "name": "Painter painter" })
    );
    let calls = p.calls.lock().unwrap().clone();
    // 120 frames (the clip and a second each side), 40 at once, 10 shared; the thing is there for 50 of them.
    assert_eq!(calls.iter().map(|c| c.frames).collect::<Vec<_>>(), [40, 40]);
    assert_eq!(calls[0].inputs["frames"], 40);
    let second = &calls[1];
    let one = SIZE.0 * SIZE.1;
    for k in 0..10 {
        assert!(
            second.mask[k * one..(k + 1) * one].iter().all(|m| *m == 0),
            "nothing asked in what is shared"
        );
        assert_eq!(
            at(&second.video, k, 130, 90),
            [0, 255, 0],
            "it goes on from what was cleaned"
        );
        assert_eq!(at(&second.video, k, 10, 10), [70 + k as u8; 3]);
    }
    assert_eq!(
        second.mask[10 * one + 90 * SIZE.0 + 93],
        255,
        "grown past the thing's edge"
    );

    let made = read(&p.file(false).await);
    assert_eq!(made.len(), 120 * one * 3);
    let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 14);
    for k in [0, 29, 39, 40, 49, 50, 80, 119] {
        let light = [40 + k as u8; 3];
        for (x, y) in [(10, 10), (300, 170), (80, 90)] {
            assert!(
                near(at(&made, k, x, y), light),
                "frame {k}: {:?}",
                at(&made, k, x, y)
            );
        }
        let there = at(&made, k, 130, 90);
        assert!(
            near(there, if k < 50 { [0, 255, 0] } else { light }),
            "frame {k}: {there:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_still_is_a_video_of_one_frame() {
    let p = setup().await;
    p.brings(remover("painter", None), Way::Right).await;
    let png = p.dir.join("media").join("사진.png");
    ffmpeg(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=0x646464:s=320x180",
            "-frames:v",
            "1",
            png.to_str().unwrap(),
        ],
        &[],
    );
    let ops = json!([
        { "op": "addAsset", "asset": { "id": "s", "path": "media/사진.png", "kind": "image", "durationFrames": 0, "srcFps": null,
            "width": 320, "height": 180, "hasAudio": false, "vfr": false, "proxy": null, "meta": {} } },
        { "op": "setItem", "sequence": p.seq, "item": "c", "patch": { "asset": "s", "in": 0, "out": 60 } }
    ]);
    let r = p
        .core
        .post("/api/ops", json!({ "actor": human(), "ops": ops }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = p.done("remove-object", thing()).await;
    assert_eq!(j["result"]["applied"], true, "{j}");
    assert_eq!(p.calls.lock().unwrap()[0].frames, 1);
    let file = p.file(false).await;
    assert_eq!(file.extension().unwrap(), "png");
    let made = read(&file);
    assert_eq!(
        (at(&made, 0, 130, 90), at(&made, 0, 10, 10)),
        ([0, 255, 0], [100; 3])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remover_that_breaks_the_contract_is_not_taken() {
    let p = setup().await;
    let mut no_mask = remover("bad", None);
    no_mask["inputs"].as_array_mut().unwrap().pop();
    let mut more = remover("bad", None);
    more["inputs"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": "prompt", "type": "text", "label": "Prompt", "required": true }));
    let mut image = remover("bad", None);
    (image["output"], image["kind"]) = (json!("image"), json!("image"));
    for (r, says) in [
        (no_mask, "mask"),
        (more, "prompt"),
        (image, "output"),
        (remover("bad", Some(2)), "frames"),
    ] {
        let a = p.write(r).await;
        assert_eq!(a.status, 400, "{}", a.text());
        assert!(a.text().contains(says), "{}", a.text());
    }
    for (way, says) in [
        (Way::Grey, "under the mask"),
        (Way::Same, "under the mask"),
        (Way::Backwards, "order of frames"),
        (Way::Short, "29 frames"),
        (Way::Small, "240 x 160"),
        (Way::NoFile, "write a video file"),
        (Way::TwoFiles, "2 files"),
        (Way::WrongKind, "write a video file"),
    ] {
        let j = p.brings(remover("bad", None), way).await;
        assert_eq!(j["result"]["works"], false, "{way:?}: {j}");
        let e = j["result"]["error"].as_str().unwrap();
        assert!(e.contains(says), "{way:?}: {e}");
    }
    let r = p.asks("remove-object", thing()).await;
    assert_eq!(r.status, 409, "none of them counts: {}", r.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn who_has_ovs_s_model_keeps_it_until_they_pick() {
    let p = setup().await;
    p.installed("big-lama");
    p.brings(remover("painter", None), Way::Right).await;
    p.brings(remover("other", None), Way::Right).await;
    let by = |j: &Value| j["result"]["model"]["id"].as_str().unwrap().to_string();
    let list = p.core.get("/api/vfx/models").await.json();
    let ids = |v: &Value| -> Vec<String> {
        (v["jobs"]["remove-object"].as_array().unwrap().iter())
            .map(|m| m["id"].as_str().unwrap().into())
            .collect()
    };
    assert_eq!(ids(&list), ["big-lama", "other", "painter"], "{list}");
    assert_eq!(list["jobs"]["cut-out"], json!([]));
    // The library lists them all under the one job, LaMa too.
    let shelf = p
        .core
        .get("/api/models/store?capability=remove-object&source=installed")
        .await
        .json();
    let mut shelf: Vec<&str> = (shelf["cards"].as_array().unwrap().iter())
        .filter_map(|c| c["id"].as_str())
        .collect();
    shelf.sort_unstable();
    assert_eq!(shelf, ["big-lama", "other", "painter"]);

    assert_eq!(by(&p.done("remove-object", thing()).await), "big-lama");
    p.undo().await;
    // Named in the call: this time only.
    assert_eq!(
        by(&p
            .done("remove-object", with(thing(), "model", "painter"))
            .await),
        "painter"
    );
    assert_eq!(p.calls.lock().unwrap()[0].model, "painter");
    p.undo().await;
    assert_eq!(by(&p.done("remove-object", thing()).await), "big-lama");
    p.undo().await;
    let r = p
        .asks("remove-object", with(thing(), "model", "birefnet"))
        .await;
    assert!(
        r.status == 400 && r.text().contains("big-lama, other, painter"),
        "{}",
        r.text()
    );

    // Picked: every time, until it is taken back.
    let pick = |model: Value| {
        p.core.post(
            "/api/vfx/models",
            json!({ "job": "remove-object", "model": model }),
        )
    };
    let r = pick(json!("painter")).await;
    assert_eq!(ids(&r.json())[0], "painter", "{}", r.text());
    assert_eq!(by(&p.done("remove-object", thing()).await), "painter");
    p.undo().await;
    assert_eq!(pick(json!("nothing")).await.status, 400);
    assert_eq!(ids(&pick(json!(null)).await.json())[0], "big-lama");
    // Without OVS's own, the one installed last.
    std::fs::remove_file(p.models.paths.marker("big-lama")).unwrap();
    assert_eq!(by(&p.done("remove-object", thing()).await), "other");
    // It makes no media by itself.
    let g = json!({ "model": "painter", "inputs": {}, "actor": human() });
    let g = p.core.post("/api/generate", g).await;
    assert!(
        g.status == 400 && g.text().contains("remove_object"),
        "{}",
        g.text()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cut_out_goes_evenly_from_part_to_part() {
    let p = setup().await;
    let cut = || json!({ "method": "cutout" });
    let r = p.asks("mask", cut()).await;
    assert_eq!(
        (r.status, &r.json()["error"]["item"]),
        (409, &json!("birefnet")),
        "{}",
        r.text()
    );
    let j = p.brings(cutter("cutter", 80), Way::Light(0)).await;
    assert_eq!(j["result"]["works"], true, "{j}");
    assert!(
        j["result"]["output"]["note"].is_string(),
        "it took everything or nothing: {j}"
    );

    let j = p.done("mask", cut()).await;
    assert_eq!(
        (&j["result"]["applied"], &j["result"]["model"]["id"]),
        (&json!(true), &json!("cutter")),
        "{j}"
    );
    let calls = p.calls.lock().unwrap().clone();
    // 120 frames, 80 at once, 16 shared.
    assert_eq!(calls.iter().map(|c| c.frames).collect::<Vec<_>>(), [80, 56]);
    assert_eq!(
        at(&calls[1].video, 0, 5, 5),
        [40 + 64; 3],
        "the shared ones are the clip's own"
    );
    let mask = read(&p.file(true).await);
    let light = |k: usize| i32::from(at(&mask, k, 100, 100)[0]);
    assert_eq!(
        (light(0), light(63), light(80), light(119)),
        (50, 50, 100, 100)
    );
    assert!(
        (64..80).all(|k| light(k) > light(k - 1) && light(k) < 100),
        "{:?}",
        (60..84).map(light).collect::<Vec<_>>()
    );

    // Subject on top takes the same model when the clip has no mask, and BiRefNet once that is there.
    p.undo().await;
    p.installed("birefnet");
    let j = p.done("subject-on-top", json!({})).await;
    assert_eq!(
        (&j["result"]["effect"], &j["result"]["model"]["id"]),
        (&json!("Subject on top"), &json!("birefnet")),
        "{j}"
    );
    let r = p
        .asks(
            "mask",
            json!({ "method": "select", "target": thing()["target"], "model": "cutter" }),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
}
