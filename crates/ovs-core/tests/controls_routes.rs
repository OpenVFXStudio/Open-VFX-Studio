//! Control maps as project assets (stage 2d, Task 3, Decisions 3, 4, 5, 7 and 8): a clip's source frame as a
//! reference, maps made by the detectors and OVS's own runner, pose edits and remakes as one undoable change, and the
//! routes agents use. The engine is faked: it writes real PNGs with OVS's ffmpeg, so the core probes real files.
use crate::common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::proxy_colour::png;
use common::*;
use ovs_core::models::Models;
use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The pose the fake detectors find: one person, nose and neck only.
fn found_pose() -> Value {
    let mut body = vec![Value::Null; 18];
    body[0] = json!([0.5, 0.2]);
    body[1] = json!([0.5, 0.3]);
    json!({"width": 64, "height": 36, "people": [{"body": body}]})
}

/// Plays `python -m ovs_engine generate`: each job is kept; `control.png` is written at the reference's size (or
/// the pose's size for a re-render).
struct FakeEngine {
    jobs: Arc<Mutex<Vec<Value>>>,
    /// While set, each run waits for a permit of `gate` (to change the project mid-job).
    hold: Arc<std::sync::atomic::AtomicBool>,
    gate: Arc<tokio::sync::Semaphore>,
}

impl Default for FakeEngine {
    fn default() -> Self {
        FakeEngine {
            jobs: Default::default(),
            hold: Default::default(),
            gate: Arc::new(tokio::sync::Semaphore::new(0)),
        }
    }
}

struct Done(Option<tokio::sync::oneshot::Receiver<i32>>);
impl ChildProc for Done {
    fn wait(&mut self) -> BoxFuture<'_, std::io::Result<Option<i32>>> {
        Box::pin(async move { Ok(Some(self.0.take().unwrap().await.unwrap_or(1))) })
    }
    fn start_kill(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn ffmpeg(args: &[&str]) {
    let ok = std::process::Command::new(ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)"))
        .args(["-y", "-hide_banner", "-loglevel", "error"])
        .args(args)
        .status()
        .unwrap();
    assert!(ok.success(), "{args:?}");
}

/// The first grey value of a picture (its top-left pixel).
fn grey_at_origin(file: &Path) -> u8 {
    let o = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(file)
        .args(["-f", "rawvideo", "-pix_fmt", "gray", "-"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    o.stdout[0]
}

fn control_result(job: &Value) -> Value {
    let dir = PathBuf::from(job["out"].as_str().unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("control.png");
    let i = &job["inputs"];
    let runner = job["runner"].as_str().unwrap_or("");
    let rerender = runner == "controlmap" && i["kind"] == "pose";
    if rerender {
        let (w, h) = (
            i["width"].as_u64().unwrap_or(64),
            i["height"].as_u64().unwrap_or(36),
        );
        ffmpeg(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c=black:s={w}x{h}"),
            "-frames:v",
            "1",
            out.to_str().unwrap(),
        ]);
    } else {
        ffmpeg(&[
            "-i",
            i["image"].as_str().unwrap(),
            "-vf",
            "negate",
            "-frames:v",
            "1",
            out.to_str().unwrap(),
        ]);
    }
    let mut r = json!({"kind": "image", "files": ["control.png"]});
    match runner {
        // Without hands and face it finds nobody (`a_pose_map_without_a_person_says_so`).
        "pose-dw" if i["settings"] == json!({"hands": false, "face": false}) => {
            r["pose"] = json!({"width": 64, "height": 36, "people": []})
        }
        "pose" | "pose-dw" => r["pose"] = found_pose(),
        "controlmap" if rerender => {
            let mut p = i["pose"].clone();
            p["width"] = i["width"].clone();
            p["height"] = i["height"].clone();
            r["pose"] = p;
        }
        _ => {}
    }
    r
}

impl Spawner for FakeEngine {
    fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<Spawned> {
        let args: Vec<String> = spec
            .args
            .iter()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        let program = spec.program.to_string_lossy().to_string();
        let (mut out_w, out_r) = tokio::io::duplex(1 << 16);
        let (in_w, mut in_r) = tokio::io::duplex(1 << 16);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let jobs = self.jobs.clone();
        let (hold, gate) = (self.hold.clone(), self.gate.clone());
        let offline = spec
            .env
            .iter()
            .any(|(k, v)| k == "HF_HUB_OFFLINE" && v == "1");
        tokio::spawn(async move {
            let mut stdin = String::new();
            if program != "nvidia-smi" {
                let _ = in_r.read_to_string(&mut stdin).await;
            }
            let code = if args.iter().any(|a| a == "generate") {
                let mut job: Value = serde_json::from_str(&stdin).unwrap();
                // What the process was started with, kept beside its job.
                job["_hfOffline"] = json!(offline);
                jobs.lock().unwrap().push(job.clone());
                if hold.load(std::sync::atomic::Ordering::SeqCst) {
                    gate.acquire().await.unwrap().forget();
                }
                let result = tokio::task::spawn_blocking(move || control_result(&job))
                    .await
                    .unwrap();
                let _ = out_w
                    .write_all(format!("{}\n", json!({"result": result})).as_bytes())
                    .await;
                0
            } else {
                1
            };
            drop(out_w);
            let _ = tx.send(code);
        });
        let (_, err_r) = tokio::io::duplex(16);
        Ok(Spawned {
            stdin: Some(Box::new(in_w)),
            stdout: Some(Box::new(out_r)),
            stderr: Some(Box::new(err_r)),
            child: Box::new(Done(Some(rx))),
        })
    }
}

struct NoFetch;
impl ovs_core::agent_install::Fetch for NoFetch {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::Error::other(format!("no network in tests: {url}")))
    }
}

struct Setup {
    core: Core,
    engine: Arc<FakeEngine>,
    models: Arc<Models>,
    dir: PathBuf,
    _recipes: Tmp,
}

const DETECTORS: [&str; 3] = ["vitpose", "dwpose", "depth-anything-v2-small"];

/// A project (in a folder with spaces and Korean) with a 10 s, 64×36 video `a1` whose grey level is 20 × its
/// second, the picture `ref` (64×36), and clip `c1` on V1: at 1 s on the timeline, showing the source from 2 s
/// (in 60, out 210). ViTPose and Depth Anything are installed; DWPose is not.
async fn setup() -> Setup {
    let rec = Tmp::new("ovs-recipes-");
    for id in DETECTORS {
        std::fs::create_dir_all(rec.path().join(id)).unwrap();
        std::fs::copy(
            repo_root().join("recipes").join(id).join("recipe.json"),
            rec.path().join(id).join("recipe.json"),
        )
        .unwrap();
    }
    let engine = Arc::new(FakeEngine::default());
    let home = Tmp::new("ovs-home-");
    let models = Arc::new(crate::common::models(
        rec.path().to_path_buf(),
        PathBuf::from("engine"),
        home.path().to_path_buf(),
        engine.clone(),
        Arc::new(NoFetch),
        None,
    ));
    let py = models.paths.python();
    std::fs::create_dir_all(py.parent().unwrap()).unwrap();
    std::fs::write(&py, "").unwrap();
    for id in ["vitpose", "depth-anything-v2-small"] {
        install(&models, id);
    }
    let core = Core::boot_with(Boot {
        home: Some(home),
        models: Some(models.clone()),
        ..Default::default()
    })
    .await;
    let dir = core.tmp.path().join("내 100% 프로젝트");
    let r = core
        .api(
            "POST",
            "/api/project/create",
            Some(json!({"dir": dir.to_string_lossy(), "name": "P"})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let seq = r.json()["project"]["mainSequence"]
        .as_str()
        .unwrap()
        .to_string();
    let sq = core.get(&format!("/api/sequence/{seq}")).await.json();
    let v1 = sq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "video")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let media = dir.join("media");
    std::fs::create_dir_all(&media).unwrap();
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=black:s=64x36:r=30:d=10,geq=lum='T*20':cb=128:cr=128,setparams=range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709",
        "-c:v",
        "mpeg4",
        "-q:v",
        "2",
        media.join("clip.mp4").to_str().unwrap(),
    ]);
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=gray:s=64x36",
        "-frames:v",
        "1",
        media.join("ref.png").to_str().unwrap(),
    ]);
    let r = core
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": [
                {"op": "addAsset", "asset": {"id": "a1", "path": "media/clip.mp4", "kind": "video", "durationFrames": 300,
                    "srcFps": 30, "width": 64, "height": 36, "hasAudio": false, "vfr": false, "proxy": null, "meta": {}}},
                {"op": "addAsset", "asset": {"id": "ref", "path": "media/ref.png", "kind": "image", "durationFrames": 0,
                    "srcFps": null, "width": 64, "height": 36, "hasAudio": false, "vfr": false, "proxy": null, "meta": {}}},
                {"op": "addItem", "sequence": seq, "track": v1, "item": {"id": "c1", "type": "clip", "asset": "a1",
                    "start": 30, "in": 60, "out": 210, "volumeDb": 0, "transform": transform()}}
            ]})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    Setup {
        core,
        engine,
        models,
        dir,
        _recipes: rec,
    }
}

fn install(m: &Models, id: &str) {
    let marker = m.paths.marker(id);
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    std::fs::write(
        &marker,
        json!({"id": id, "files": [], "packages": []}).to_string(),
    )
    .unwrap();
}

impl Setup {
    async fn post(&self, path: &str, body: Value) -> Resp {
        self.core.api("POST", path, Some(body)).await
    }

    async fn asset(&self, id: &str) -> Value {
        self.core.get("/api/project").await.json()["project"]["assets"][id].clone()
    }

    fn jobs(&self) -> Vec<Value> {
        self.engine.jobs.lock().unwrap().clone()
    }

    /// Starts a job by `path` and waits for it to finish well.
    async fn job(&self, path: &str, body: Value) -> Value {
        let r = self.post(path, body).await;
        assert_eq!(r.status, 200, "{}", r.text());
        let j = self.end(r.json()["id"].as_str().unwrap()).await;
        assert_eq!(j["state"], "done", "{j}");
        j
    }

    /// The job once it has ended, however it ended.
    async fn end(&self, id: &str) -> Value {
        for _ in 0..1500 {
            let j = self.core.get(&format!("/api/jobs/{id}")).await.json();
            if ["done", "failed", "cancelled"].contains(&j["state"].as_str().unwrap_or("")) {
                return j;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("job {id} did not end");
    }

    async fn entries(&self) -> Vec<Value> {
        self.core.get("/api/history?summary=1").await.json()["entries"]
            .as_array()
            .unwrap()
            .clone()
    }

    async fn undo_last(&self) {
        let e = self.entries().await.last().unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let r = self
            .post("/api/undo", json!({"entryId": e, "actor": human()}))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        assert_eq!(
            r.json()["undone"].as_u64().map(|n| n > 0),
            Some(true),
            "{}",
            r.text()
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn reference_is_the_clips_source_frame_at_the_playhead() {
    let s = setup().await;
    // The playhead at 2 s is 1 s into the clip, which starts its source at 2 s: source 3 s (grey 60). The timeline's
    // own time would be grey 40, the source's start 0.
    let job = s
        .job(
            "/api/controls/reference",
            json!({"item": "c1", "atSec": 2.0, "actor": agent()}),
        )
        .await;
    assert_eq!(job["kind"], "control-reference", "{job}");
    assert_eq!(job["result"]["grabbed"], true, "{job}");
    let a = s.asset(job["result"]["asset"].as_str().unwrap()).await;
    assert_eq!(job["result"]["path"], a["path"], "{job}");
    assert_eq!(a["kind"], "image", "{a}");
    assert_eq!(a["role"], "reference", "{a}");
    assert_eq!(a["of"], "a1", "{a}");
    assert_eq!(a["meta"]["reference"]["item"], "c1", "{a}");
    assert_eq!(a["meta"]["reference"]["atSec"], 2.0, "{a}");
    assert_eq!(
        (a["width"].as_f64(), a["height"].as_f64()),
        (Some(64.0), Some(36.0))
    );
    let file = ovs_core::import::resolve(&s.dir, a["path"].as_str().unwrap());
    // It looks like the clip in the preview too.
    assert_eq!(png::colour_words(&std::fs::read(&file).unwrap()), [""; 0]);
    let grey = grey_at_origin(&file) as i32;
    // Luma 60 in video range reads as (60 - 16) × 255 / 219 = 51 in full-range grey (source 2 s would read 28).
    assert!((grey - 51).abs() <= 6, "grey {grey} at source 3 s");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_image_clip_is_its_own_reference() {
    let s = setup().await;
    let seq = s.core.get("/api/project").await.json()["project"]["mainSequence"]
        .as_str()
        .unwrap()
        .to_string();
    let sq = s.core.get(&format!("/api/sequence/{seq}")).await.json();
    let v1 = sq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "video")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let r = s
        .post(
            "/api/ops",
            json!({"actor": human(), "ops": [{"op": "addItem", "sequence": seq, "track": v1, "item": {"id": "still",
                "type": "clip", "asset": "ref", "start": 600, "in": 0, "out": 60, "volumeDb": 0, "transform": transform()}}]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let n = s.core.get("/api/project").await.json()["project"]["assets"]
        .as_object()
        .unwrap()
        .len();
    let job = s
        .job(
            "/api/controls/reference",
            json!({"item": "still", "atSec": 21.0}),
        )
        .await;
    assert_eq!(
        job["result"],
        json!({"asset": "ref", "grabbed": false}),
        "{job}"
    );
    // A map from the clip is a map of the picture itself.
    let job = s
        .job(
            "/api/controls/make",
            json!({"from": {"item": "still", "atSec": 21.0}, "kind": "edges"}),
        )
        .await;
    assert_eq!(job["result"]["reference"], "ref", "{job}");
    assert_eq!(job["result"]["grabbed"], false, "{job}");
    let a = s.asset(job["result"]["asset"].as_str().unwrap()).await;
    assert_eq!(a["of"], "ref", "{a}");
    let assets = s.core.get("/api/project").await.json()["project"]["assets"].clone();
    assert_eq!(
        assets.as_object().unwrap().len(),
        n + 1,
        "only the map was added"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn pose_map_from_a_clip_with_vitpose() {
    let s = setup().await;
    let job = s
        .job(
            "/api/controls/make",
            json!({"from": {"item": "c1", "atSec": 2.0}, "kind": "pose", "actor": agent()}),
        )
        .await;
    assert_eq!(job["kind"], "control-make", "{job}");
    let id = job["result"]["asset"].as_str().unwrap().to_string();
    let a = s.asset(&id).await;
    assert_eq!(a["role"], "control", "{a}");
    assert_eq!(a["kind"], "image", "{a}");
    let reference = s.asset(a["of"].as_str().unwrap()).await;
    assert_eq!(reference["role"], "reference", "{reference}");
    assert_eq!(reference["of"], "a1", "{reference}");
    let c = &a["meta"]["control"];
    assert_eq!(c["kind"], "pose", "{c}");
    assert_eq!(c["detector"], "vitpose", "{c}");
    assert_eq!(c["licence"], "Apache-2.0", "{c}");
    assert_eq!(
        c["label"],
        json!({"use": "commercial", "credit": false}),
        "{c}"
    );
    assert_eq!(c["settings"], json!({}), "{c}");
    assert_eq!(c["from"], json!({"item": "c1", "atSec": 2.0}), "{c}");
    assert_eq!(c["pose"], found_pose(), "{c}");
    assert!(ovs_core::import::resolve(&s.dir, a["path"].as_str().unwrap()).is_file());

    // The engine ran ViTPose on the reference with both repositories at their pinned commits.
    let jobs = s.jobs();
    let e = jobs.last().unwrap();
    assert_eq!(e["runner"], "pose", "{e}");
    assert_eq!(e["inputs"]["kind"], "pose", "{e}");
    assert_eq!(
        e["inputs"]["image"],
        json!(
            ovs_core::import::resolve(&s.dir, reference["path"].as_str().unwrap())
                .to_string_lossy()
        ),
        "{e}"
    );
    assert_eq!(
        e["modelFiles"],
        json!({
            "usyd-community/vitpose-base-simple": "a93ac0c67e0b7e2c55287d21d4c460c8f3c54d45",
            "PekingU/rtdetr_r50vd": "df939e661d8c52e80608d1ec566561aabd25a4e7"
        }),
        "{e}"
    );
    assert!(e.get("offline").is_none(), "{e}");
    // The detector's files are installed: the run never downloads.
    assert_eq!(e["_hfOffline"], true, "{e}");

    // What GET says.
    let g = s.core.get(&format!("/api/controls/{id}")).await;
    assert_eq!(g.status, 200, "{}", g.text());
    let g = g.json();
    assert_eq!(g["kind"], "pose");
    assert_eq!(g["detector"], "vitpose");
    assert_eq!(g["settings"], json!({}));
    assert_eq!(g["pose"], found_pose());
    assert_eq!(g["label"], json!({"use": "commercial", "credit": false}));
}

#[tokio::test(flavor = "multi_thread")]
async fn dwpose_map_is_labelled_non_commercial() {
    let s = setup().await;
    install(&s.models, "dwpose");
    let job = s
        .job(
            "/api/controls/make",
            json!({"from": {"asset": "ref"}, "kind": "pose", "detector": "dwpose", "settings": {"face": false}, "actor": human()}),
        )
        .await;
    let id = job["result"]["asset"].as_str().unwrap();
    let a = s.asset(id).await;
    assert_eq!(a["of"], "ref", "{a}");
    let c = &a["meta"]["control"];
    assert_eq!(c["detector"], "dwpose", "{c}");
    assert_eq!(c["label"]["use"], "nonCommercial", "{c}");
    assert_eq!(
        c["licenceName"], "COCO-WholeBody (CC BY-NC 4.0) training data",
        "{c}"
    );
    assert_eq!(c["from"], json!({"asset": "ref"}), "{c}");
    assert_eq!(c["settings"], json!({"face": false}), "{c}");
    let e = s.jobs().last().unwrap().clone();
    assert_eq!(e["runner"], "pose-dw", "{e}");
    assert_eq!(e["inputs"]["settings"], json!({"face": false}), "{e}");
}

/// Nobody in the picture, or nobody the model knows for a person (a drawing): the map is there to place joints on by
/// hand, and whoever asked is told that it is empty.
#[tokio::test(flavor = "multi_thread")]
async fn a_pose_map_without_a_person_says_so() {
    let s = setup().await;
    install(&s.models, "dwpose");
    let make = async |settings: Value| {
        s.job(
            "/api/controls/make",
            json!({"from": {"asset": "ref"}, "kind": "pose", "detector": "dwpose", "settings": settings, "actor": agent()}),
        )
        .await
    };
    let job = make(json!({"hands": false, "face": false})).await;
    let note = job["result"]["note"].as_str().unwrap_or_default();
    assert!(note.contains("No person was found"), "{job}");
    assert!(note.contains("set_pose"), "{job}");
    let a = s.asset(job["result"]["asset"].as_str().unwrap()).await;
    assert_eq!(a["meta"]["control"]["pose"]["people"], json!([]), "{a}");
    let found = make(json!({"face": false})).await;
    assert!(found["result"].get("note").is_none(), "{found}");
}

#[tokio::test(flavor = "multi_thread")]
async fn edges_need_no_model_and_remake_is_one_undoable_change() {
    let s = setup().await;
    let job = s
        .job(
            "/api/controls/make",
            json!({"from": {"asset": "ref"}, "kind": "edges", "actor": agent()}),
        )
        .await;
    let id = job["result"]["asset"].as_str().unwrap().to_string();
    let before = s.asset(&id).await;
    let c = &before["meta"]["control"];
    assert_eq!(c["kind"], "edges", "{c}");
    assert!(c.get("detector").is_none_or(Value::is_null), "{c}");
    assert_eq!(c["settings"], json!({"low": 100, "high": 200}), "{c}");
    assert_eq!(
        c["label"],
        json!({"use": "commercial", "credit": false}),
        "{c}"
    );
    let e = s.jobs().last().unwrap().clone();
    assert_eq!(e["runner"], "controlmap", "{e}");
    assert_eq!(
        e["inputs"]["settings"],
        json!({"low": 100, "high": 200}),
        "{e}"
    );
    assert!(e.get("modelFiles").is_none(), "{e}");
    assert_eq!(e["_hfOffline"], false, "own runner: no Hugging Face at all");

    let n = s.entries().await.len();
    let job = s
        .job(
            "/api/controls/remake",
            json!({"asset": id, "settings": {"low": 50}, "actor": agent()}),
        )
        .await;
    assert_eq!(job["kind"], "control-remake", "{job}");
    let after = s.asset(&id).await;
    assert_ne!(after["path"], before["path"], "a new file");
    assert_eq!(
        after["path"],
        format!("generated/{}/control.png", job["id"].as_str().unwrap()),
        "the job's own file"
    );
    assert_eq!(job["result"]["path"], after["path"]);
    assert!(ovs_core::import::resolve(&s.dir, after["path"].as_str().unwrap()).is_file());
    assert_eq!(
        after["meta"]["control"]["settings"],
        json!({"low": 50, "high": 200})
    );
    assert_eq!(
        s.jobs().last().unwrap()["inputs"]["settings"],
        json!({"low": 50, "high": 200})
    );
    assert_eq!(s.entries().await.len(), n + 1, "one change");

    s.undo_last().await;
    let undone = s.asset(&id).await;
    assert_eq!(undone["path"], before["path"]);
    assert_eq!(undone["meta"], before["meta"]);
    assert!(ovs_core::import::resolve(&s.dir, before["path"].as_str().unwrap()).is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn pose_edit_is_a_new_file_and_one_change_undo_and_redo() {
    let s = setup().await;
    let job = s
        .job(
            "/api/controls/make",
            json!({"from": {"asset": "ref"}, "kind": "pose", "actor": human()}),
        )
        .await;
    let id = job["result"]["asset"].as_str().unwrap().to_string();
    let before = s.asset(&id).await;
    let n = s.entries().await.len();

    let mut edited = found_pose();
    edited["people"][0]["body"][0] = json!([0.4, 0.25]);
    let job = s
        .job(
            "/api/controls/pose",
            json!({"asset": id, "pose": edited, "actor": agent()}),
        )
        .await;
    assert_eq!(job["kind"], "control-pose", "{job}");
    let e = s.jobs().last().unwrap().clone();
    assert_eq!(e["runner"], "controlmap", "{e}");
    assert_eq!(e["inputs"]["kind"], "pose", "{e}");
    assert_eq!(e["inputs"]["pose"], edited, "{e}");
    assert_eq!(
        (
            e["inputs"]["width"].as_u64(),
            e["inputs"]["height"].as_u64()
        ),
        (Some(64), Some(36))
    );
    let after = s.asset(&id).await;
    assert_eq!(
        after["path"],
        format!("generated/{}/control.png", job["id"].as_str().unwrap()),
        "{after}"
    );
    assert_eq!(after["meta"]["control"]["pose"], edited, "{after}");
    assert_eq!(after["meta"]["control"]["detector"], "vitpose", "{after}");
    assert_eq!(s.entries().await.len(), n + 1, "one change");

    // Undo: the previous picture and joints.
    s.undo_last().await;
    let undone = s.asset(&id).await;
    assert_eq!(undone["path"], before["path"]);
    assert_eq!(undone["meta"]["control"]["pose"], found_pose());
    // Redo (undoing the undo): the edit again.
    s.undo_last().await;
    let redone = s.asset(&id).await;
    assert_eq!(redone["path"], after["path"]);
    assert_eq!(redone["meta"]["control"]["pose"], edited);

    // Another edit gets a file of its own: the earlier pictures stay for Undo.
    s.job(
        "/api/controls/pose",
        json!({"asset": id, "pose": found_pose(), "actor": human()}),
    )
    .await;
    let last = s.asset(&id).await["path"].as_str().unwrap().to_string();
    assert!(last != after["path"] && last != before["path"], "{last}");
    for p in [
        &last,
        after["path"].as_str().unwrap(),
        before["path"].as_str().unwrap(),
    ] {
        assert!(ovs_core::import::resolve(&s.dir, p).is_file(), "{p}");
    }
}

/// 2d UX: a pose sent without its size (an agent's) is drawn at the map's own size, and the size is kept with the
/// joints (the studio's editor reads it); a size that does not match the map is the map's too. A pose edited by hand
/// is marked, so the studio can ask before a fresh frame replaces it.
#[tokio::test(flavor = "multi_thread")]
async fn a_pose_without_its_size_takes_the_maps_and_an_edit_is_marked() {
    let s = setup().await;
    let id = pose_map(&s).await;
    assert!(
        s.asset(&id).await["meta"]["control"]
            .get("edited")
            .is_none(),
        "a fresh map is not edited"
    );
    for given in [
        json!({"people": found_pose()["people"].clone()}),
        json!({"width": 512, "height": 512, "people": found_pose()["people"].clone()}),
    ] {
        let job = s
            .job(
                "/api/controls/pose",
                json!({"asset": id, "pose": given, "actor": agent()}),
            )
            .await;
        assert_eq!(job["state"], "done", "{job}");
        let e = s.jobs().last().unwrap().clone();
        assert_eq!(
            (
                &e["inputs"]["pose"]["width"],
                &e["inputs"]["pose"]["height"]
            ),
            (&json!(64), &json!(36)),
            "{e}"
        );
        let a = s.asset(&id).await;
        let pose = &a["meta"]["control"]["pose"];
        assert_eq!(
            (&pose["width"], &pose["height"]),
            (&json!(64), &json!(36)),
            "{a}"
        );
        assert_eq!(a["meta"]["control"]["edited"], true, "{a}");
    }
}

/// A pose map made from `ref`, and its asset id.
async fn pose_map(s: &Setup) -> String {
    let job = s
        .job(
            "/api/controls/make",
            json!({"from": {"asset": "ref"}, "kind": "pose", "actor": human()}),
        )
        .await;
    job["result"]["asset"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn one_edit_of_a_map_at_a_time() {
    let s = setup().await;
    let id = pose_map(&s).await;
    let other = pose_map(&s).await;
    s.engine
        .hold
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let first = s
        .post(
            "/api/controls/pose",
            json!({"asset": id, "pose": found_pose()}),
        )
        .await;
    assert_eq!(first.status, 200, "{}", first.text());
    // A second edit of the same map (a pose or a remake) waits for none: it is refused while the first runs.
    for (path, body) in [
        (
            "/api/controls/pose",
            json!({"asset": id, "pose": found_pose()}),
        ),
        ("/api/controls/remake", json!({"asset": id, "settings": {}})),
    ] {
        let r = s.post(path, body).await;
        assert_eq!(r.status, 409, "{}", r.text());
        assert_eq!(r.json()["error"]["code"], "Busy", "{}", r.text());
        assert_eq!(r.json()["error"]["item"], json!(id));
    }
    // Another map is free.
    let r = s
        .post(
            "/api/controls/pose",
            json!({"asset": other, "pose": found_pose()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    s.engine.gate.add_permits(2);
    let j = s.end(first.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    s.end(r.json()["id"].as_str().unwrap()).await;
    s.engine
        .hold
        .store(false, std::sync::atomic::Ordering::SeqCst);
    // Once it ended, the map can be edited again.
    s.job(
        "/api/controls/pose",
        json!({"asset": id, "pose": found_pose()}),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_of_a_map_that_changed_meanwhile_is_not_applied() {
    let s = setup().await;
    let id = pose_map(&s).await;
    s.engine
        .hold
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let mut edited = found_pose();
    edited["people"][0]["body"][0] = json!([0.1, 0.1]);
    let r = s
        .post("/api/controls/pose", json!({"asset": id, "pose": edited}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    // While it runs, the map changes (here: an op changes its meta).
    let mut meta = s.asset(&id).await["meta"].clone();
    meta["control"]["note"] = json!("changed");
    let o = s
        .post(
            "/api/ops",
            json!({"actor": human(), "ops": [{"op": "setAsset", "asset": id, "patch": {"meta": meta}}]}),
        )
        .await;
    assert_eq!(o.status, 200, "{}", o.text());
    let changed = s.asset(&id).await;
    s.engine.gate.add_permits(1);
    let j = s.end(r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "failed", "{j}");
    assert!(j["error"].as_str().unwrap().contains("changed"), "{j}");
    assert_eq!(s.asset(&id).await, changed, "nothing applied");
}

/// The clip's frame was already grabbed when the map is cancelled: neither it nor the job's folder stays.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_map_leaves_no_files() {
    let s = setup().await;
    s.engine
        .hold
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let r = s
        .post(
            "/api/controls/make",
            json!({"from": {"item": "c1"}, "kind": "pose"}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    let out = s.dir.join("generated").join(&id);
    for _ in 0..1500 {
        if out.join("reference.png").is_file() && !s.jobs().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(out.join("reference.png").is_file());
    s.post(&format!("/api/jobs/{id}/cancel"), json!({})).await;
    assert_eq!(s.end(&id).await["state"], "cancelled");
    assert!(!out.exists(), "{}", out.display());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_map_whose_file_is_outside_the_project_is_not_edited() {
    let s = setup().await;
    let id = pose_map(&s).await;
    let outside = s.core.tmp.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::copy(s.dir.join("media").join("ref.png"), outside.join("map.png")).unwrap();
    let absolute = outside.join("map.png").to_string_lossy().to_string();
    for path in [
        absolute.as_str(),
        "../outside/map.png",
        "media/../../outside/map.png",
    ] {
        let o = s
            .post(
                "/api/ops",
                json!({"actor": human(), "ops": [{"op": "setAsset", "asset": id, "patch": {"path": path}}]}),
            )
            .await;
        assert_eq!(o.status, 200, "{}", o.text());
        for (route, body) in [
            (
                "/api/controls/pose",
                json!({"asset": id, "pose": found_pose()}),
            ),
            ("/api/controls/remake", json!({"asset": id, "settings": {}})),
        ] {
            let r = s.post(route, body).await;
            assert_eq!(r.status, 400, "{path} {route}: {}", r.text());
        }
    }
    let left: Vec<_> = std::fs::read_dir(&outside)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left.len(), 1, "nothing written outside: {left:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_detector_that_is_not_installed_is_named() {
    let s = setup().await;
    let r = s
        .post(
            "/api/controls/make",
            json!({"from": {"asset": "ref"}, "kind": "pose", "detector": "dwpose", "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(
        r.json()["error"]["code"],
        "ModelNotInstalled",
        "{}",
        r.text()
    );
    assert_eq!(r.json()["error"]["item"], "dwpose", "{}", r.text());
    assert!(
        r.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("DWPose")
    );

    std::fs::remove_file(s.models.paths.marker("depth-anything-v2-small")).unwrap();
    let r = s
        .post(
            "/api/controls/make",
            json!({"from": {"asset": "ref"}, "kind": "normal", "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["item"], "depth-anything-v2-small");
    assert!(s.jobs().is_empty(), "nothing ran");
}

#[tokio::test(flavor = "multi_thread")]
async fn depth_and_normal_use_the_depth_model() {
    let s = setup().await;
    for kind in ["depth", "normal"] {
        let job = s
            .job(
                "/api/controls/make",
                json!({"from": {"asset": "ref"}, "kind": kind, "actor": agent()}),
            )
            .await;
        let a = s.asset(job["result"]["asset"].as_str().unwrap()).await;
        assert_eq!(a["meta"]["control"]["kind"], kind);
        assert_eq!(a["meta"]["control"]["detector"], "depth-anything-v2-small");
        let e = s.jobs().last().unwrap().clone();
        assert_eq!(e["runner"], "depth", "{e}");
        assert_eq!(e["inputs"]["kind"], kind, "{e}");
        assert_eq!(
            e["modelFiles"],
            json!({"depth-anything/Depth-Anything-V2-Small-hf": e["revision"]}),
            "{e}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_requests_are_refused() {
    let s = setup().await;
    for (body, code) in [
        // A detector of another kind.
        (
            json!({"from": {"asset": "ref"}, "kind": "depth", "detector": "vitpose"}),
            400,
        ),
        (json!({"from": {"asset": "ref"}, "kind": "lines"}), 400),
        (json!({"from": {"asset": "a1"}, "kind": "edges"}), 400),
        (json!({"from": {"asset": "nope"}, "kind": "edges"}), 404),
        (
            json!({"from": {"asset": "ref"}, "kind": "edges", "settings": {"low": 300}}),
            400,
        ),
        (
            json!({"from": {"asset": "ref"}, "kind": "edges", "settings": 5}),
            400,
        ),
        // Settings a kind does not take (a misspelt one is not ignored).
        (
            json!({"from": {"asset": "ref"}, "kind": "edges", "settings": {"lo": 5}}),
            400,
        ),
        (
            json!({"from": {"asset": "ref"}, "kind": "depth", "settings": {"foo": 1}}),
            400,
        ),
        (
            json!({"from": {"asset": "ref"}, "kind": "pose", "settings": {"hands": true}}),
            400,
        ),
    ] {
        let r = s.post("/api/controls/make", body.clone()).await;
        assert_eq!(r.status, code, "{body}: {}", r.text());
    }
    // Only a control map is read or edited as one.
    let g = s.core.get("/api/controls/ref").await;
    assert_eq!(g.status, 400, "{}", g.text());
    let g = s.core.get("/api/controls/nope").await;
    assert_eq!(g.status, 404, "{}", g.text());
    let r = s
        .post(
            "/api/controls/pose",
            json!({"asset": "ref", "pose": found_pose()}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    // A pose edit is for a pose map.
    let job = s
        .job(
            "/api/controls/make",
            json!({"from": {"asset": "ref"}, "kind": "edges"}),
        )
        .await;
    let id = job["result"]["asset"].as_str().unwrap();
    let r = s
        .post(
            "/api/controls/pose",
            json!({"asset": id, "pose": found_pose()}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = s
        .post(
            "/api/controls/pose",
            json!({"asset": id, "pose": {"people": 3}}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
}

/// Final review I1: the detectors make control maps; they are not generation models. `generate` refuses them with
/// a code that names the right tool, and the models list marks them.
#[tokio::test(flavor = "multi_thread")]
async fn detectors_are_not_generation_models() {
    let s = setup().await;
    for id in ["vitpose", "depth-anything-v2-small"] {
        let r = s
            .post(
                "/api/generate",
                json!({"model": id, "inputs": {"source": "ref"}, "actor": agent()}),
            )
            .await;
        assert_eq!(r.status, 400, "{id}: {}", r.text());
        assert_eq!(r.json()["error"]["code"], "ControlDetector", "{}", r.text());
        assert!(
            r.json()["error"]["message"]
                .as_str()
                .unwrap()
                .contains("make_control_map"),
            "{}",
            r.text()
        );
    }
    assert!(s.jobs().is_empty(), "nothing ran");
    let models = s.core.get("/api/models").await.json();
    for m in models["models"].as_array().unwrap() {
        let detector = DETECTORS.contains(&m["id"].as_str().unwrap());
        assert_eq!(m["controlDetector"] == true, detector, "{m}");
    }
}

/// Final review I3: `kind: "reference"` is the picture an IP-Adapter takes. From a clip it is the clip's source frame,
/// grabbed as a reference asset (as `/api/controls/reference` does); from an image asset it is that asset. Either way
/// a job whose result names the asset; no detector, no settings.
#[tokio::test(flavor = "multi_thread")]
async fn a_reference_is_the_picture_itself() {
    let s = setup().await;
    let job = s
        .job(
            "/api/controls/make",
            json!({"from": {"item": "c1", "atSec": 2.0}, "kind": "reference", "actor": agent()}),
        )
        .await;
    assert_eq!(job["kind"], "control-reference", "{job}");
    assert_eq!(job["result"]["grabbed"], true, "{job}");
    assert_eq!(job["result"]["kind"], "reference", "{job}");
    let a = s.asset(job["result"]["asset"].as_str().unwrap()).await;
    assert_eq!(a["role"], "reference", "{a}");
    assert_eq!(a["of"], "a1", "{a}");
    let n = s.core.get("/api/project").await.json()["project"]["assets"]
        .as_object()
        .unwrap()
        .len();
    let job = s
        .job(
            "/api/controls/make",
            json!({"from": {"asset": "ref"}, "kind": "reference", "actor": agent()}),
        )
        .await;
    assert_eq!(
        job["result"],
        json!({"asset": "ref", "reference": "ref", "grabbed": false, "kind": "reference"}),
        "{job}"
    );
    let assets = s.core.get("/api/project").await.json()["project"]["assets"].clone();
    assert_eq!(assets.as_object().unwrap().len(), n, "nothing added");
    assert!(s.jobs().is_empty(), "no engine run");
    for body in [
        json!({"from": {"asset": "a1"}, "kind": "reference"}),
        json!({"from": {"asset": "ref"}, "kind": "reference", "detector": "vitpose"}),
        json!({"from": {"asset": "ref"}, "kind": "reference", "settings": {"low": 1}}),
    ] {
        let r = s.post("/api/controls/make", body.clone()).await;
        assert_eq!(r.status, 400, "{body}: {}", r.text());
    }
}

/// Final review M1: the map's picture is served only from inside the project, as a PNG the browser must not sniff.
#[tokio::test(flavor = "multi_thread")]
async fn the_map_picture_is_read_only_from_inside_the_project() {
    let s = setup().await;
    let id = pose_map(&s).await;
    let r = s.core.get(&format!("/api/controls/{id}/image")).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("content-type").as_deref(), Some("image/png"));
    assert_eq!(
        r.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    let outside = s.core.tmp.path().join("secret.txt");
    std::fs::write(&outside, "not yours").unwrap();
    for path in [
        outside.to_string_lossy().to_string(),
        "../secret.txt".to_string(),
    ] {
        let o = s
            .post(
                "/api/ops",
                json!({"actor": agent(), "ops": [{"op": "setAsset", "asset": id, "patch": {"path": path}}]}),
            )
            .await;
        assert_eq!(o.status, 200, "{}", o.text());
        let r = s.core.get(&format!("/api/controls/{id}/image")).await;
        assert_eq!(r.status, 400, "{path}: {}", r.text());
        assert!(!r.text().contains("not yours"));
    }
}

/// 2d UX review: the control tools are chain steps. make_control_map's answer is a job the chain waits for; the next
/// step takes the map by `{"$from", "path": "asset"}`: set_pose (which waits for the map, then for its own job) and
/// generate (here refused for its unknown model, after the map reached it).
#[tokio::test(flavor = "multi_thread")]
async fn control_tools_are_chain_steps() {
    let s = setup().await;
    let r = s
        .post(
            "/api/chains",
            json!({ "label": "pose", "actor": agent(), "side": "external", "steps": [
                { "id": "m", "tool": "make_control_map", "args": { "from": { "asset": "ref" }, "kind": "pose" } },
                { "tool": "set_pose", "args": { "asset": { "$from": "m", "path": "asset" },
                    "pose": { "people": [{ "joints": { "right_wrist": [0.3, 0.2] } }] } } },
                { "tool": "generate", "args": { "model": "no-such-model", "inputs": { "prompt": "x" },
                    "addons": [{ "id": "cn", "image": { "$from": "m", "path": "asset" } }] } },
            ]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = s.end(r.json()["job"]["id"].as_str().unwrap()).await;
    let steps = j["result"]["steps"].as_array().unwrap().clone();
    assert_eq!(steps[0]["state"], "done", "{j}");
    assert_eq!(steps[1]["state"], "done", "{j}");
    let map = steps[0]["output"]["asset"].as_str().unwrap().to_string();
    assert_eq!(steps[1]["output"]["asset"], map.as_str(), "{j}");
    // The pose edit landed: the wrist moved, the nose the detector found stayed.
    let a = s.asset(&map).await;
    let body = &a["meta"]["control"]["pose"]["people"][0]["body"];
    assert_eq!(body[4], json!([0.3, 0.2]), "{a}");
    assert_eq!(body[0], json!([0.5, 0.2]), "{a}");
    // generate got the map (its refusal is its own, not an unresolved $from).
    assert_eq!(steps[2]["state"], "failed", "{j}");
    let err = steps[2].to_string();
    assert!(!err.contains("$from"), "{err}");
}

/// Control maps, references and pose edits belong to the project they were asked in, also when they still wait in the
/// queue as another is opened: here a copy of it, which has the very same clip, picture and map by their ids.
#[tokio::test(flavor = "multi_thread")]
async fn queued_maps_are_made_in_the_project_they_were_asked_in() {
    let s = setup().await;
    let map = pose_map(&s).await;
    let old = s.asset(&map).await;
    let held = s.core.hold_the_queue().await;
    let mut ids = Vec::new();
    for (path, body) in [
        (
            "/api/controls/make",
            json!({"from": {"item": "c1", "atSec": 2.0}, "kind": "edges", "actor": human()}),
        ),
        (
            "/api/controls/reference",
            json!({"item": "c1", "atSec": 2.0, "actor": agent()}),
        ),
        (
            "/api/controls/pose",
            json!({"asset": map, "pose": found_pose(), "actor": human()}),
        ),
    ] {
        let r = s.post(path, body).await;
        assert_eq!(r.status, 200, "{}", r.text());
        ids.push(r.json()["id"].as_str().unwrap().to_string());
    }
    let copy = s.core.open_a_copy(&s.dir).await;
    let before = s.core.contents().await;
    held.let_go();
    for id in &ids {
        let j = s.end(id).await;
        s.core.waits_for(&j, &s.dir, &copy, &before).await;
    }
    s.core.open(&s.dir).await;
    let (made, grabbed, posed) = (&ids[0], &ids[1], &ids[2]);
    let there = |p: &Value, path: String| {
        let assets = p["project"]["assets"].as_object().unwrap();
        assets.values().find(|a| a["path"] == path).cloned()
    };
    let mut p = Value::Null;
    for _ in 0..1500 {
        p = s.core.get("/api/project").await.json();
        if there(&p, format!("generated/{made}/control.png")).is_some()
            && there(&p, format!("generated/{grabbed}/reference.png")).is_some()
            && there(&p, format!("generated/{posed}/control.png")).is_some()
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let edges = there(&p, format!("generated/{made}/control.png")).expect("the edges");
    let of = there(&p, format!("generated/{made}/reference.png")).expect("their picture");
    assert_eq!(
        (&edges["role"], &edges["of"]),
        (&json!("control"), &of["id"])
    );
    assert!(there(&p, format!("generated/{grabbed}/reference.png")).is_some());
    let edited = there(&p, format!("generated/{posed}/control.png")).expect("the pose edit");
    assert_eq!(edited["id"], json!(map));
    assert_eq!(edited["meta"]["control"]["edited"], true);
    assert_ne!(edited["path"], old["path"]);
}

/// A map that changed in its project before the edit that waited for it could land keeps that change; the edit is not
/// tried again at every opening.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_edit_of_a_map_that_changed_is_left_out() {
    let s = setup().await;
    let map = pose_map(&s).await;
    let held = s.core.hold_the_queue().await;
    let r = s
        .post(
            "/api/controls/pose",
            json!({"asset": map, "pose": found_pose(), "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    let mut meta = s.asset(&map).await["meta"].clone();
    meta["control"]["note"] = json!("changed");
    let o = s
        .post(
            "/api/ops",
            json!({"actor": human(), "ops": [{"op": "setAsset", "asset": map, "patch": {"meta": meta}}]}),
        )
        .await;
    assert_eq!(o.status, 200, "{}", o.text());
    let changed = s.asset(&map).await;
    let copy = s.core.open_a_copy(&s.dir).await;
    let before = s.core.contents().await;
    held.let_go();
    let j = s.end(&id).await;
    s.core.waits_for(&j, &s.dir, &copy, &before).await;
    let waits = s.dir.join("generated").join(&id);
    assert!(waits.join("landing.json").is_file());
    s.core.open(&s.dir).await;
    until("nothing waits", || {
        !waits.join("landing.json").exists() && !waits.join("landing.taking").exists()
    })
    .await;
    assert_eq!(s.asset(&map).await, changed);
}
