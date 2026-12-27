//! VFX (Open-VFX-Studio-dev specs/2026-12-07-vfx-compositing-design.md): masks made by jobs, find by words, targets,
//! the apply rules, and the three effects. The engine is faked; its frames are real PNGs made with OVS's ffmpeg, so
//! the core's own encoding runs.
use crate::common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use common::*;
use ovs_core::models::Models;
use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

type Call = (Vec<String>, String);

struct FakeEngine {
    calls: Arc<Mutex<Vec<Call>>>,
    /// While held, generate calls wait for a permit (to change the project mid-job).
    gate: Arc<tokio::sync::Semaphore>,
    hold: Arc<std::sync::atomic::AtomicBool>,
}

impl Default for FakeEngine {
    fn default() -> Self {
        FakeEngine {
            calls: Default::default(),
            gate: Arc::new(tokio::sync::Semaphore::new(0)),
            hold: Default::default(),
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

/// Writes `n` frames of `color` as `<dir>/%05d.png`.
fn frames(dir: &std::path::Path, n: usize, color: &str, fps: f64) {
    std::fs::create_dir_all(dir).unwrap();
    let src = format!("color=c={color}:s=64x36:r={fps}:d={}", n as f64 / fps);
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        &src,
        "-frames:v",
        &n.to_string(),
        &dir.join("%05d.png")
            .to_str()
            .unwrap()
            .replace('%', "%%")
            .replacen("%%05d", "%05d", 1),
    ]);
}

impl Spawner for FakeEngine {
    fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<Spawned> {
        let args: Vec<String> = spec
            .args
            .iter()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        let spec_program = spec.program.to_string_lossy().to_string();
        let (mut out_w, out_r) = tokio::io::duplex(1 << 16);
        let (in_w, mut in_r) = tokio::io::duplex(1 << 16);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let (log, gate, hold) = (self.calls.clone(), self.gate.clone(), self.hold.clone());
        if args.last().map(String::as_str) == Some("engine") {
            // The long-lived engine (a family recipe's generation): each request is logged as ["engine", op].
            tokio::spawn(async move {
                use tokio::io::AsyncBufReadExt;
                let _ = out_w.write_all(b"{\"ready\":true}\n").await;
                let mut lines = tokio::io::BufReader::new(in_r).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let req: Value = serde_json::from_str(&line).unwrap();
                    let op = req["op"].as_str().unwrap_or_default().to_string();
                    log.lock()
                        .unwrap()
                        .push((vec!["engine".into(), op.clone()], line.clone()));
                    let answer = match op.as_str() {
                        "run" => {
                            let out = PathBuf::from(req["out"].as_str().unwrap()).join("image.png");
                            ffmpeg(&[
                                "-f",
                                "lavfi",
                                "-i",
                                "color=c=red:s=64x36",
                                "-frames:v",
                                "1",
                                out.to_str().unwrap(),
                            ]);
                            json!({"id": req["id"], "result": {"kind": "image", "files": ["image.png"]}})
                        }
                        "status" => {
                            json!({"status": {"parts": [], "vramFreeGb": null, "ramGb": 8.0}})
                        }
                        "park" => json!({"parked": true}),
                        "unload" => json!({"unloaded": true}),
                        _ => break,
                    };
                    if out_w
                        .write_all(format!("{answer}\n").as_bytes())
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                drop(out_w);
                let _ = tx.send(0);
            });
            let (_, err_r) = tokio::io::duplex(16);
            return Ok(Spawned {
                stdin: Some(Box::new(in_w)),
                stdout: Some(Box::new(out_r)),
                stderr: Some(Box::new(err_r)),
                child: Box::new(Done(Some(rx))),
            });
        }
        if args.iter().any(|a| a == "serve") {
            // A picking session: one line in, one line out, until quit.
            tokio::spawn(async move {
                use tokio::io::AsyncBufReadExt;
                log.lock().unwrap().push((args.clone(), String::new()));
                let mut lines = tokio::io::BufReader::new(in_r).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let req: Value = serde_json::from_str(&line).unwrap();
                    let answer = match req["op"].as_str() {
                        Some("load") => json!({"ready": true}),
                        // A box at the very corner: the engine hangs (never answers).
                        Some("pick") if req["box"][0] == json!(0.0) => {
                            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
                            break;
                        }
                        Some("pick") => {
                            let out = req["out"].as_str().unwrap().to_string();
                            ffmpeg(&[
                                "-f",
                                "lavfi",
                                "-i",
                                "color=c=white:s=64x36",
                                "-frames:v",
                                "1",
                                &out,
                            ]);
                            log.lock()
                                .unwrap()
                                .push((vec!["pick".into()], line.clone()));
                            json!({"mask": out})
                        }
                        _ => break,
                    };
                    if out_w
                        .write_all(
                            format!(
                                "{answer}
"
                            )
                            .as_bytes(),
                        )
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                drop(out_w);
                let _ = tx.send(0);
            });
            let (_, err_r) = tokio::io::duplex(16);
            return Ok(Spawned {
                stdin: Some(Box::new(in_w)),
                stdout: Some(Box::new(out_r)),
                stderr: Some(Box::new(err_r)),
                child: Box::new(Done(Some(rx))),
            });
        }
        tokio::spawn(async move {
            let mut stdin = String::new();
            // nvidia-smi gets no stdin (a real one is never piped): only the engine reads its job.
            if spec_program != "nvidia-smi" {
                let _ = in_r.read_to_string(&mut stdin).await;
            }
            log.lock().unwrap().push((args.clone(), stdin.clone()));
            let mut out = String::new();
            let code = if args.iter().any(|a| a == "generate") {
                if hold.load(std::sync::atomic::Ordering::SeqCst) {
                    gate.acquire().await.unwrap().forget();
                }
                let job: Value = serde_json::from_str(&stdin).unwrap();
                let dir = PathBuf::from(job["out"].as_str().unwrap());
                let i = &job["inputs"];
                let (from, to, fps) = (
                    i["fromSec"].as_f64().unwrap_or(0.0),
                    i["toSec"].as_f64().unwrap_or(0.0),
                    i["fps"].as_f64().unwrap_or(30.0),
                );
                let n = (((to - from) * fps).round() as usize).max(1);
                let result = match job["runner"].as_str().unwrap_or("") {
                    "sam-mask" | "matte" => {
                        frames(&dir.join("mask"), n, "white", fps);
                        json!({"kind": "mask", "frames": "mask/%05d.png", "fromSec": from, "toSec": from + n as f64 / fps, "fps": fps})
                    }
                    "detect" => {
                        ffmpeg(&[
                            "-f",
                            "lavfi",
                            "-i",
                            "color=c=gray:s=640x360",
                            "-frames:v",
                            "1",
                            dir.join("frame.png").to_str().unwrap(),
                        ]);
                        json!({"kind": "objects", "width": 640, "height": 360, "frame": "frame.png", "objects": [
                            {"label": "cup", "box": [100.0, 50.0, 300.0, 250.0], "score": 0.9},
                            {"label": "cup", "box": [400.0, 100.0, 500.0, 200.0], "score": 0.5},
                            // A malformed answer is skipped, never a crash.
                            {"label": "cup", "box": [1.0, 2.0], "score": 0.1}
                        ]})
                    }
                    "inpaint" => {
                        frames(&dir.join("frames"), n, "green", fps);
                        json!({"kind": "video", "frames": "frames/%05d.png", "fps": fps, "fromSec": from, "toSec": from + n as f64 / fps})
                    }
                    other => panic!("unexpected runner {other}"),
                };
                out.push_str(&format!("{}\n", json!({"progress": 0.5})));
                out.push_str(&format!("{}\n", json!({"result": result})));
                0
            } else {
                1
            };
            let _ = out_w.write_all(out.as_bytes()).await;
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

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

struct Setup {
    core: Core,
    engine: Arc<FakeEngine>,
    models: Arc<Models>,
    seq: String,
    v1: String,
    _recipes: Tmp,
    _families: Option<Tmp>,
}

impl Setup {
    async fn api(&self, method: &str, path: &str, body: Option<Value>) -> Resp {
        self.core.api(method, path, body).await
    }
    async fn clip(&self, id: &str) -> Value {
        let s = self
            .api("GET", &format!("/api/sequence/{}", self.seq), None)
            .await
            .json();
        s["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|t| t["items"].as_array().unwrap().clone())
            .find(|i| i["id"] == id)
            .unwrap_or(Value::Null)
    }
    async fn ops(&self, ops: Value) {
        let r = self
            .api(
                "POST",
                "/api/ops",
                Some(json!({"actor": human(), "ops": ops})),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
    }
    fn engine_jobs(&self) -> Vec<Value> {
        self.engine
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(a, _)| a.iter().any(|x| x == "generate"))
            .map(|(_, s)| serde_json::from_str(s).unwrap())
            .collect()
    }
}

/// A project with a 640×360, 10 s video `a1` and clip `c1` on V1 at 0 showing source 1 s–4 s. The four VFX models are
/// "installed".
async fn setup() -> Setup {
    setup_with(false).await
}

/// [`setup`], with Z-Image Turbo (a family recipe, run in the long-lived engine) installed too when `family`.
async fn setup_with(family: bool) -> Setup {
    let rec = Tmp::new("ovs-recipes-");
    let fam = family.then(|| {
        let fam = Tmp::new("ovs-families-");
        std::fs::create_dir_all(rec.path().join("z-image-turbo")).unwrap();
        std::fs::copy(
            repo_root().join("crates/ovs-core/tests/fixtures/z-image-turbo/recipe.json"),
            rec.path().join("z-image-turbo/recipe.json"),
        )
        .unwrap();
        std::fs::create_dir_all(fam.path().join("z-image-turbo")).unwrap();
        std::fs::copy(
            repo_root().join("crates/ovs-core/tests/fixtures/z-image-turbo/family.json"),
            fam.path().join("z-image-turbo/family.json"),
        )
        .unwrap();
        fam
    });
    for id in [
        "sam2-hiera-large",
        "birefnet",
        "grounding-dino-tiny",
        "big-lama",
    ] {
        std::fs::create_dir_all(rec.path().join(id)).unwrap();
        std::fs::copy(
            repo_root().join("recipes").join(id).join("recipe.json"),
            rec.path().join(id).join("recipe.json"),
        )
        .unwrap();
    }
    let engine = Arc::new(FakeEngine::default());
    let home = Tmp::new("ovs-home-");
    let mut models = crate::common::models(
        rec.path().to_path_buf(),
        PathBuf::from("engine"),
        home.path().to_path_buf(),
        engine.clone(),
        Arc::new(NoFetch),
        None,
    );
    if let Some(fam) = &fam {
        models = models.with_families_dir(fam.path().to_path_buf());
    }
    let models = Arc::new(models);
    let py = models.paths.python();
    std::fs::create_dir_all(py.parent().unwrap()).unwrap();
    std::fs::write(&py, "").unwrap();
    if family {
        // Every variant installed, and the family's packages: a run needs no pip.
        let m = models.paths.marker("z-image-turbo");
        std::fs::create_dir_all(m.parent().unwrap()).unwrap();
        std::fs::write(
            &m,
            json!({"id": "z-image-turbo", "files": [],
                "packages": ["diffusers>=0.43", "transformers>=5", "accelerate>=1.16", "sentencepiece", "pillow", "gguf"],
                "variants": {"text_encoder": ["bf16", "fp8"], "transformer": ["bf16", "fp8", "q8", "q6", "q4"], "vae": ["bf16"]}})
            .to_string(),
        )
        .unwrap();
    }
    for id in [
        "sam2-hiera-large",
        "birefnet",
        "grounding-dino-tiny",
        "big-lama",
    ] {
        let m = models.paths.marker(id);
        std::fs::create_dir_all(m.parent().unwrap()).unwrap();
        std::fs::write(&m, "{}").unwrap();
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
    let sq = core
        .api("GET", &format!("/api/sequence/{seq}"), None)
        .await
        .json();
    let v1 = sq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "video")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let s = Setup {
        core,
        engine,
        models,
        seq,
        v1,
        _recipes: rec,
        _families: fam,
    };
    s.ops(json!([
        {"op": "addAsset", "asset": {"id": "a1", "path": "media/clip.mp4", "kind": "video", "durationFrames": 300, "srcFps": 30,
            "width": 640, "height": 360, "hasAudio": true, "vfr": false, "proxy": null, "meta": {}}},
        {"op": "addItem", "sequence": s.seq, "track": s.v1, "item": {"id": "c1", "type": "clip", "asset": "a1", "start": 0, "in": 30, "out": 120,
            "volumeDb": 0, "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}}}
    ]))
    .await;
    s
}

async fn job_done(s: &Setup, id: &str) -> Value {
    // A minute: these jobs encode with ffmpeg while every other test does.
    for _ in 0..6000 {
        let j = s.api("GET", &format!("/api/jobs/{id}"), None).await.json();
        if ["done", "failed", "cancelled"].contains(&j["state"].as_str().unwrap_or("")) {
            return j;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("job {id} did not end");
}

async fn mask_job(s: &Setup, body: Value) -> Value {
    let r = s.api("POST", "/api/vfx/mask", Some(body)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = job_done(s, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    j
}

#[tokio::test(flavor = "multi_thread")]
async fn mask_job_attaches_mask() {
    let s = setup().await;
    let j = mask_job(&s, json!({"item": "c1", "target": {"points": [{"x": 0.5, "y": 0.5, "keep": true}]}, "method": "select", "atSec": 1.0, "actor": human()})).await;
    // Its size (the clip's frames) lets the next mask's time be guessed.
    assert_eq!(j["size"], 90.0, "{j}");
    let job = &s.engine_jobs()[0];
    assert_eq!(job["runner"], "sam-mask");
    let i = &job["inputs"];
    // The clip shows source 1–4 s; the mask covers 1 s more on each side (clamped at 0), at the project fps.
    assert_eq!(
        (
            i["fromSec"].as_f64(),
            i["toSec"].as_f64(),
            i["fps"].as_f64(),
            i["atSec"].as_f64()
        ),
        (Some(0.0), Some(5.0), Some(30.0), Some(2.0))
    );
    assert_eq!(i["points"], json!([{"x": 320.0, "y": 180.0, "keep": true}]));
    let c = s.clip("c1").await;
    let m = &c["mask"];
    assert_eq!(
        (
            m["invert"].as_bool(),
            m["feather"].as_f64(),
            m["grow"].as_f64()
        ),
        (Some(false), Some(2.0), Some(0.0))
    );
    let p = s.api("GET", "/api/project", None).await.json();
    let a = &p["project"]["assets"][m["asset"].as_str().unwrap()];
    assert_eq!(
        (
            a["role"].as_str(),
            a["of"].as_str(),
            a["maskFromSec"].as_f64(),
            a["maskToSec"].as_f64()
        ),
        (Some("mask"), Some("a1"), Some(0.0), Some(5.0))
    );
    let file = PathBuf::from(p["dir"].as_str().unwrap()).join(a["path"].as_str().unwrap());
    assert!(
        file.is_file() && file.extension().unwrap() == "mkv",
        "{}",
        file.display()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_points_outside_clip() {
    let s = setup().await;
    s.ops(json!([{"op": "setItem", "sequence": s.seq, "item": "c1", "patch": {"transform": {"scale": 0.5}}}])).await;
    let r = s.api("POST", "/api/vfx/mask", Some(json!({"item": "c1", "target": {"points": [{"x": 0.05, "y": 0.05, "keep": true}]}, "method": "select", "actor": human()}))).await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("OutsideClip")),
        "{}",
        r.text()
    );
    assert!(s.engine_jobs().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn cutout_method_uses_matte() {
    let s = setup().await;
    mask_job(
        &s,
        json!({"item": "c1", "method": "cutout", "actor": human()}),
    )
    .await;
    let job = &s.engine_jobs()[0];
    assert_eq!(
        (job["runner"].as_str(), job["inputs"]["output"].as_str()),
        (Some("matte"), Some("mask"))
    );
    assert!(s.clip("c1").await["mask"].is_object());
}

#[tokio::test(flavor = "multi_thread")]
async fn what_target_uses_detect() {
    let s = setup().await;
    mask_job(
        &s,
        json!({"item": "c1", "target": {"what": "cup"}, "method": "select", "actor": agent()}),
    )
    .await;
    let jobs = s.engine_jobs();
    assert_eq!(
        (
            jobs[0]["runner"].as_str(),
            jobs[0]["inputs"]["query"].as_str()
        ),
        (Some("detect"), Some("cup"))
    );
    // The best match's box, in source pixels.
    assert_eq!(
        (jobs[1]["runner"].as_str(), &jobs[1]["inputs"]["box"]),
        (Some("sam-mask"), &json!([100.0, 50.0, 300.0, 250.0]))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn comment_target_uses_region() {
    let s = setup().await;
    s.ops(json!([{"op": "addComment", "sequence": s.seq, "comment": {"id": "m1", "at": 45, "region": {"x": 0.25, "y": 0.25, "w": 0.5, "h": 0.5},
        "drawing": null, "itemIds": ["c1"], "text": "remove this", "screenshot": null, "author": "user", "status": "pending", "resolution": null,
        "createdAt": "2026-12-07T00:00:00Z"}}])).await;
    mask_job(
        &s,
        json!({"item": "c1", "target": {"comment": "m1"}, "method": "select", "actor": agent()}),
    )
    .await;
    let i = &s.engine_jobs()[0]["inputs"];
    assert_eq!(
        (&i["box"], i["atSec"].as_f64()),
        (&json!([160.0, 90.0, 480.0, 270.0]), Some(2.5))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn find_returns_boxes_in_output_frame_and_picture() {
    let s = setup().await;
    let r = s
        .api(
            "POST",
            "/api/vfx/find",
            Some(json!({"item": "c1", "query": "cup", "atSec": 1.0})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let v = r.json();
    let o = &v["objects"][0];
    let near = |a: &Value, b: f64| (a.as_f64().unwrap() - b).abs() < 1e-3;
    assert_eq!(
        (o["id"].as_i64(), o["label"].as_str()),
        (Some(1), Some("cup"))
    );
    assert!(
        near(&o["box"]["x"], 100.0 / 640.0)
            && near(&o["box"]["y"], 50.0 / 360.0)
            && near(&o["box"]["w"], 200.0 / 640.0)
            && near(&o["box"]["h"], 200.0 / 360.0),
        "{o}"
    );
    assert_eq!(v["objects"].as_array().unwrap().len(), 2);
    assert!(
        v["image"].as_str().unwrap().starts_with("iVBOR"),
        "a PNG with the boxes numbered"
    );
    // Each object's box on that picture (0..1), and the picture's size: the studio cuts a thumbnail of each.
    assert_eq!(v["size"], json!({"w": 640.0, "h": 360.0}));
    let c = &v["objects"][1]["crop"];
    assert!(
        near(&c["x"], 400.0 / 640.0)
            && near(&c["y"], 100.0 / 360.0)
            && near(&c["w"], 100.0 / 640.0)
            && near(&c["h"], 100.0 / 360.0),
        "{c}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn job_result_follows_apply_rules() {
    let s = setup().await;
    s.engine
        .hold
        .store(true, std::sync::atomic::Ordering::SeqCst);
    // 1. The clip is deleted while the job runs: nothing applied, nothing offered.
    let r = s
        .api(
            "POST",
            "/api/vfx/mask",
            Some(json!({"item": "c1", "method": "cutout", "actor": human()})),
        )
        .await;
    s.ops(json!([{"op": "deleteItem", "sequence": s.seq, "item": "c1"}]))
        .await;
    s.engine.gate.add_permits(1);
    assert_eq!(
        job_done(&s, r.json()["id"].as_str().unwrap()).await["state"],
        "done"
    );
    assert!(
        s.api("GET", "/api/vfx/offers", None).await.json()["offers"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    // 2. The agent's run ended meanwhile: the clip is untouched and the user is offered the mask.
    s.ops(json!([{"op": "addItem", "sequence": s.seq, "track": s.v1, "item": {"id": "c2", "type": "clip", "asset": "a1", "start": 0, "in": 30, "out": 120,
        "volumeDb": 0, "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}}}])).await;
    let run = s
        .api(
            "POST",
            "/api/runs",
            Some(json!({"actor": agent(), "description": "cut out"})),
        )
        .await
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let r = s
        .api(
            "POST",
            "/api/vfx/mask",
            Some(json!({"item": "c2", "method": "cutout", "actor": agent(), "runId": run})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    s.api(
        "POST",
        &format!("/api/runs/{run}/end"),
        Some(json!({"actor": agent()})),
    )
    .await;
    s.engine.gate.add_permits(1);
    assert_eq!(
        job_done(&s, r.json()["id"].as_str().unwrap()).await["state"],
        "done"
    );
    assert!(s.clip("c2").await.get("mask").is_none());
    let offers = s.api("GET", "/api/vfx/offers", None).await.json()["offers"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!((offers.len(), offers[0]["item"].as_str()), (1, Some("c2")));
    let a = s
        .api(
            "POST",
            &format!(
                "/api/vfx/offers/{}/apply",
                offers[0]["id"].as_str().unwrap()
            ),
            Some(json!({})),
        )
        .await;
    assert_eq!(a.status, 200, "{}", a.text());
    assert!(s.clip("c2").await["mask"].is_object());
    assert!(
        s.api("GET", "/api/vfx/offers", None).await.json()["offers"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn needs_model_when_not_installed() {
    let s = setup().await;
    std::fs::remove_file(s.models.paths.marker("sam2-hiera-large")).unwrap();
    let r = s
        .api(
            "POST",
            "/api/vfx/mask",
            Some(json!({"item": "c1", "method": "select", "actor": agent()})),
        )
        .await;
    assert_eq!(
        (
            r.status,
            r.json()["error"]["code"].as_str(),
            r.json()["error"]["item"].as_str()
        ),
        (409, Some("NeedsModel"), Some("sam2-hiera-large")),
        "{}",
        r.text()
    );
    assert!(
        r.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("SAM 2.1")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn set_mask_changes_and_removes() {
    let s = setup().await;
    mask_job(
        &s,
        json!({"item": "c1", "method": "cutout", "actor": human()}),
    )
    .await;
    let r = s
        .api(
            "POST",
            "/api/vfx/mask/set",
            Some(json!({"item": "c1", "invert": true, "feather": 5, "actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let m = s.clip("c1").await["mask"].clone();
    assert_eq!(
        (
            m["invert"].as_bool(),
            m["feather"].as_f64(),
            m["grow"].as_f64()
        ),
        (Some(true), Some(5.0), Some(0.0))
    );
    s.api(
        "POST",
        "/api/vfx/mask/set",
        Some(json!({"item": "c1", "remove": true, "actor": human()})),
    )
    .await;
    assert!(s.clip("c1").await.get("mask").is_none());
}

// --- the three effects (Task 7) ---------------------------------------------------------------------------

async fn tracks(s: &Setup) -> Vec<Value> {
    s.api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await
        .json()["tracks"]
        .as_array()
        .unwrap()
        .clone()
}

async fn last_entry(s: &Setup) -> String {
    let h = s.api("GET", "/api/history?summary=1", None).await.json();
    h["entries"].as_array().unwrap().last().unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn undo_last(s: &Setup) {
    let e = last_entry(s).await;
    let r = s
        .api(
            "POST",
            "/api/undo",
            Some(json!({"entryId": e, "actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

async fn effect(s: &Setup, path: &str, body: Value) -> Value {
    let r = s.api("POST", path, Some(body)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let v = r.json();
    if v["kind"].is_string() && v["state"].is_string() {
        let j = job_done(s, v["id"].as_str().unwrap()).await;
        assert_eq!(j["state"], "done", "{j}");
        return j;
    }
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn subject_on_top_adds_masked_silent_copy_above() {
    let s = setup().await;
    let before = tracks(&s).await;
    // No mask yet: a cut-out job first, then the copy.
    effect(
        &s,
        "/api/vfx/subject-on-top",
        json!({"item": "c1", "actor": human()}),
    )
    .await;
    let t = tracks(&s).await;
    // An empty track for titles behind the subject, then the subject's track (/api/ops cannot insert tracks between).
    assert_eq!(t.len(), before.len() + 2);
    let vi = t.iter().position(|x| x["id"] == s.v1).unwrap();
    let behind = &t[vi + 1];
    assert_eq!(
        (
            behind["kind"].as_str(),
            behind["name"].as_str(),
            behind["items"].as_array().unwrap().len()
        ),
        (Some("video"), Some("Behind subject"), 0)
    );
    let above = &t[vi + 2];
    assert_eq!(above["kind"], "video");
    let copy = &above["items"][0];
    assert_eq!(
        (
            copy["linkedTo"].as_str(),
            copy["audio"].as_bool(),
            copy["start"].as_i64(),
            copy["in"].as_i64(),
            copy["out"].as_i64()
        ),
        (Some("c1"), Some(false), Some(0), Some(30), Some(120))
    );
    assert!(copy["mask"]["asset"].is_string());
    assert!(
        s.clip("c1").await.get("mask").is_none(),
        "the original stays unmasked"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn replace_background_puts_asset_below_cut_to_length() {
    let s = setup().await;
    s.ops(json!([{"op": "addAsset", "asset": {"id": "bg", "path": "media/sky.png", "kind": "image", "durationFrames": 0, "srcFps": null,
        "width": 1920, "height": 1080, "hasAudio": false, "vfr": false, "proxy": null, "meta": {}}}])).await;
    effect(
        &s,
        "/api/vfx/replace-background",
        json!({"item": "c1", "asset": "bg", "actor": human()}),
    )
    .await;
    assert!(
        s.clip("c1").await["mask"].is_object(),
        "the subject is kept by its mask"
    );
    let t = tracks(&s).await;
    let vi = t.iter().position(|x| x["id"] == s.v1).unwrap();
    let below = &t[vi - 1];
    let bg = &below["items"][0];
    assert_eq!(
        (
            below["kind"].as_str(),
            bg["asset"].as_str(),
            bg["start"].as_i64(),
            bg["out"].as_i64().unwrap() - bg["in"].as_i64().unwrap()
        ),
        (Some("video"), Some("bg"), Some(0), 90)
    );
    // A background is picture only: a video background's sound would play over the clip's.
    assert_eq!(bg["audio"], false, "{bg}");
}

/// A real 10 s source for the project's a1 (removal encodes from it).
fn real_source(s: &Setup) {
    let dir = s.core.tmp.path().join("내 100% 프로젝트").join("media");
    std::fs::create_dir_all(&dir).unwrap();
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=640x360:r=30:d=10",
        "-f",
        "lavfi",
        "-i",
        "sine=f=440:d=10",
        "-c:v",
        "mpeg4",
        "-q:v",
        "5",
        "-c:a",
        "aac",
        "-shortest",
        dir.join("clip.mp4").to_str().unwrap(),
    ]);
}

#[tokio::test(flavor = "multi_thread")]
async fn remove_object_swaps_to_cleaned_range() {
    let s = setup().await;
    real_source(&s);
    effect(
        &s,
        "/api/vfx/remove-object",
        json!({"item": "c1", "target": {"what": "cup"}, "actor": human()}),
    )
    .await;
    let runners: Vec<String> = s
        .engine_jobs()
        .iter()
        .map(|j| j["runner"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(runners, ["detect", "sam-mask", "inpaint"]);
    let c = s.clip("c1").await;
    assert_ne!(c["asset"], "a1");
    // The cleaned file covers source 0–5 s (the clip's 1–4 s plus 1 s handles): the same picture shows.
    assert_eq!((c["in"].as_i64(), c["out"].as_i64()), (Some(30), Some(120)));
    let p = s.api("GET", "/api/project", None).await.json();
    let a = &p["project"]["assets"][c["asset"].as_str().unwrap()];
    assert_eq!(
        (a["durationFrames"].as_i64(), a["hasAudio"].as_bool()),
        (Some(150), Some(true)),
        "{a}"
    );
    // The model's frames, in a file that says what it holds.
    let dir = s.core.tmp.path().join("내 100% 프로젝트");
    let file = ovs_core::import::resolve(&dir, a["path"].as_str().unwrap());
    assert!(ovs_media::probe(&file).await.unwrap().says_709);
}

/// Live check (2026-12-12): sound a little shorter than the picture (common in generated videos) cut the cleaned video
/// short, so a clip using the whole source could not be switched to it ("past the end").
#[tokio::test(flavor = "multi_thread")]
async fn remove_object_keeps_every_frame_when_the_sound_is_shorter() {
    let s = setup().await;
    let dir = s.core.tmp.path().join("내 100% 프로젝트").join("media");
    std::fs::create_dir_all(&dir).unwrap();
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=640x360:r=30:d=10",
        "-f",
        "lavfi",
        "-i",
        "sine=f=440:d=9.5",
        "-c:v",
        "mpeg4",
        "-q:v",
        "5",
        "-c:a",
        "aac",
        dir.join("clip.mp4").to_str().unwrap(),
    ]);
    s.ops(json!([{"op": "setItem", "sequence": s.seq, "item": "c1", "patch": {"asset": "a1", "in": 0, "out": 300}}]))
        .await;
    let j = effect(
        &s,
        "/api/vfx/remove-object",
        json!({"item": "c1", "target": {"box": {"x": 0.4, "y": 0.4, "w": 0.2, "h": 0.2}}, "actor": human()}),
    )
    .await;
    assert_eq!(j["result"]["applied"], true, "{j}");
    let c = s.clip("c1").await;
    assert_ne!(c["asset"], "a1");
    assert_eq!((c["in"].as_i64(), c["out"].as_i64()), (Some(0), Some(300)));
}

/// Remove object after Replace background keeps the background showing: the clip's mask comes along onto the cleaned
/// video (the same file and settings, timed to the new source, which starts at the cleaned range's start).
#[tokio::test(flavor = "multi_thread")]
async fn remove_object_keeps_the_mask_on_the_cleaned_clip() {
    let s = setup().await;
    real_source(&s);
    // The clip shows source 2–4 s: the cleaned file starts at 1 s (the 1 s handle), so its times move by 1 s.
    s.ops(json!([{"op": "setItem", "sequence": s.seq, "item": "c1", "patch": {"asset": "a1", "in": 60, "out": 120}}])).await;
    s.ops(json!([{"op": "addAsset", "asset": {"id": "bg", "path": "media/sky.png", "kind": "image", "durationFrames": 0, "srcFps": null,
        "width": 1920, "height": 1080, "hasAudio": false, "vfr": false, "proxy": null, "meta": {}}}])).await;
    effect(
        &s,
        "/api/vfx/replace-background",
        json!({"item": "c1", "asset": "bg", "actor": human()}),
    )
    .await;
    s.ops(json!([{"op": "setItem", "sequence": s.seq, "item": "c1", "patch": {"mask": {"asset": s.clip("c1").await["mask"]["asset"], "invert": true, "feather": 5, "grow": -2}}}])).await;
    let before = s.clip("c1").await;
    let p = s.api("GET", "/api/project", None).await.json();
    let old = p["project"]["assets"][before["mask"]["asset"].as_str().unwrap()].clone();
    effect(
        &s,
        "/api/vfx/remove-object",
        json!({"item": "c1", "target": {"what": "cup"}, "actor": human()}),
    )
    .await;
    let c = s.clip("c1").await;
    assert_ne!(c["asset"], before["asset"]);
    let m = &c["mask"];
    assert!(m.is_object(), "the background stays replaced: {c}");
    assert_eq!(
        (
            m["invert"].as_bool(),
            m["feather"].as_f64(),
            m["grow"].as_f64()
        ),
        (Some(true), Some(5.0), Some(-2.0)),
        "{m}"
    );
    let p = s.api("GET", "/api/project", None).await.json();
    let a = &p["project"]["assets"][m["asset"].as_str().unwrap()];
    assert_eq!(a["role"], "mask", "{a}");
    assert_eq!(a["path"], old["path"], "the same mask file: {a}");
    assert_eq!(a["of"], c["asset"], "a mask of the cleaned video: {a}");
    let shift = (before["in"].as_f64().unwrap() - c["in"].as_f64().unwrap()) / 30.0;
    assert_eq!(shift, 1.0, "{c}");
    assert_eq!(
        a["maskFromSec"].as_f64().unwrap(),
        old["maskFromSec"].as_f64().unwrap() - shift,
        "{a}"
    );
    assert_eq!(
        a["maskToSec"].as_f64().unwrap(),
        old["maskToSec"].as_f64().unwrap() - shift,
        "{a}"
    );
}

/// Live check: a source without sound hung the cleaned video's encode (an optional audio input with -shortest).
#[tokio::test(flavor = "multi_thread")]
async fn remove_object_from_a_silent_source() {
    let s = setup().await;
    let dir = s.core.tmp.path().join("내 100% 프로젝트").join("media");
    std::fs::create_dir_all(&dir).unwrap();
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=640x360:r=30:d=10",
        "-c:v",
        "mpeg4",
        "-q:v",
        "5",
        dir.join("clip.mp4").to_str().unwrap(),
    ]);
    s.ops(json!([{"op": "setAsset", "asset": "a1", "patch": {"hasAudio": false}}]))
        .await;
    let r = s.api("POST", "/api/vfx/remove-object", Some(json!({"item": "c1", "target": {"box": {"x": 0.4, "y": 0.4, "w": 0.2, "h": 0.2}}, "actor": human()}))).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    let j = tokio::time::timeout(std::time::Duration::from_secs(60), job_done(&s, &id))
        .await
        .expect("the removal finishes");
    assert_eq!(j["state"], "done", "{j}");
    let c = s.clip("c1").await;
    let p = s.api("GET", "/api/project", None).await.json();
    assert_eq!(
        p["project"]["assets"][c["asset"].as_str().unwrap()]["hasAudio"],
        false
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn each_effect_is_one_undo() {
    let s = setup().await;
    real_source(&s);
    effect(
        &s,
        "/api/vfx/mask",
        json!({"item": "c1", "method": "cutout", "actor": human()}),
    )
    .await;
    let masked = tracks(&s).await;
    effect(
        &s,
        "/api/vfx/subject-on-top",
        json!({"item": "c1", "actor": human()}),
    )
    .await;
    undo_last(&s).await;
    let strip = |t: Vec<Value>| -> Vec<Value> {
        t.into_iter()
            .map(|mut x| {
                for i in x["items"].as_array_mut().unwrap() {
                    i.as_object_mut().unwrap().remove("version");
                }
                x
            })
            .collect()
    };
    assert_eq!(strip(tracks(&s).await), strip(masked.clone()));
    effect(&s, "/api/vfx/remove-object", json!({"item": "c1", "target": {"box": {"x": 0.4, "y": 0.4, "w": 0.2, "h": 0.2}}, "actor": human()})).await;
    assert_ne!(s.clip("c1").await["asset"], "a1");
    undo_last(&s).await;
    let c = s.clip("c1").await;
    assert_eq!(
        (
            c["asset"].as_str(),
            c["in"].as_i64(),
            c["out"].as_i64(),
            c["mask"].is_object()
        ),
        (Some("a1"), Some(30), Some(120), true)
    );
}

// --- masked preview proxies (Task 8) ----------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn masked_preview_is_made_once_and_served() {
    let s = setup().await;
    real_source(&s);
    effect(
        &s,
        "/api/vfx/mask",
        json!({"item": "c1", "method": "cutout", "actor": human()}),
    )
    .await;
    let mask = s.clip("c1").await["mask"]["asset"]
        .as_str()
        .unwrap()
        .to_string();
    let url = format!("/api/vfx/preview?asset=a1&mask={mask}&invert=0&feather=2&grow=0");
    let r = s.api("GET", &url, None).await.json();
    assert_eq!(r["state"], "making", "{r}");
    assert_eq!(
        job_done(&s, r["job"].as_str().unwrap()).await["state"],
        "done"
    );
    // Asking again while it exists: ready at once, the same key; no second job.
    let r2 = s.api("GET", &url, None).await.json();
    assert_eq!(
        (r2["state"].as_str(), r2["key"].is_string()),
        (Some("ready"), true),
        "{r2}"
    );
    let jobs = s.api("GET", "/api/jobs", None).await.json()["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|j| j["kind"] == "vfx-preview")
        .count();
    assert_eq!(jobs, 1);
    let path = r2["path"].as_str().unwrap().to_string();
    assert!(
        path.starts_with("cache/masked/") && path.ends_with(".webm"),
        "{path}"
    );
    let file = s.core.tmp.path().join("내 100% 프로젝트").join(&path);
    let p = ovs_media::probe(&file).await.unwrap();
    assert!(p.alpha, "a VP9 proxy with alpha");
    assert!(p.says_709, "in the colours the render has");
    let served = s.api("GET", &format!("/media/{path}"), None).await;
    assert_eq!(served.status, 200);
    // Other settings are another proxy.
    let r3 = s
        .api(
            "GET",
            &format!("/api/vfx/preview?asset=a1&mask={mask}&invert=1&feather=2&grow=0"),
            None,
        )
        .await
        .json();
    assert_eq!(r3["state"], "making");
    // So is one of another file at the same place, the clip's or the mask's.
    let dir = s.core.tmp.path().join("내 100% 프로젝트");
    let masks = s.api("GET", "/api/project", None).await.json();
    let masks = &masks["project"]["assets"][&mask]["path"];
    let mut keys = vec![r2["key"].clone()];
    for file in ["media/clip.mp4", masks.as_str().unwrap()] {
        let file = dir.join(file);
        let was = std::fs::metadata(&file).unwrap().modified().unwrap();
        let f = std::fs::File::options().write(true).open(&file).unwrap();
        f.set_modified(was + std::time::Duration::from_secs(60))
            .unwrap();
        drop(f);
        let r = s.api("GET", &url, None).await.json();
        assert_eq!(r["state"], "making", "{} is another", file.display());
        assert!(!keys.contains(&r["key"]), "{r}");
        keys.push(r["key"].clone());
        job_done(&s, r["job"].as_str().unwrap()).await;
    }
}

// --- picking on the preview (Task 9) ----------------------------------------------------------------------

fn serve_spawns(s: &Setup) -> usize {
    s.engine
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(a, _)| a.iter().any(|x| x == "serve"))
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn pick_session_reuses_one_engine() {
    let s = setup().await;
    real_source(&s);
    let r = s
        .api(
            "POST",
            "/api/vfx/pick/start",
            Some(json!({"item": "c1", "atSec": 1.0})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let session = r.json()["session"].as_str().unwrap().to_string();
    assert_eq!(r.json()["atSec"].as_f64(), Some(2.0));
    for (x, keep) in [(0.5, true), (0.6, true), (0.3, false)] {
        let p = s.api("POST", "/api/vfx/pick/point", Some(json!({"session": session, "target": {"points": [{"x": x, "y": 0.5, "keep": keep}]}}))).await;
        assert_eq!(p.status, 200, "{}", p.text());
        let rel = p.json()["mask"].as_str().unwrap().to_string();
        assert!(
            s.core
                .tmp
                .path()
                .join("내 100% 프로젝트")
                .join(&rel)
                .is_file(),
            "{rel}"
        );
    }
    assert_eq!(serve_spawns(&s), 1, "one engine for all clicks");
    let picks: Vec<Value> = s
        .engine
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(a, _)| a == &["pick".to_string()])
        .map(|(_, l)| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        picks[2]["points"],
        json!([{"x": 192.0, "y": 180.0, "keep": false}])
    );
    s.api(
        "POST",
        "/api/vfx/pick/stop",
        Some(json!({"session": session})),
    )
    .await;
    // The session's frame and mask pictures are gone with it.
    let pick_dir = s
        .core
        .tmp
        .path()
        .join("내 100% 프로젝트")
        .join("cache")
        .join("pick");
    let left: Vec<String> = std::fs::read_dir(&pick_dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.starts_with(&session))
                .collect()
        })
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
    let gone = s
        .api(
            "POST",
            "/api/vfx/pick/point",
            Some(json!({"session": session, "target": {"points": [{"x": 0.5, "y": 0.5}]}})),
        )
        .await;
    assert_eq!(gone.status, 404);
}

/// The picture SAM picks on is the frame as it is decoded (a phone video's turn applied), whatever size the asset
/// says: clicks are mapped onto that frame, and the studio is told where the frame is, to show it under the tool.
#[tokio::test(flavor = "multi_thread")]
async fn pick_maps_clicks_onto_the_frame_it_picks_on() {
    let s = setup().await;
    // A portrait file, where the asset says 640×360.
    let dir = s.core.tmp.path().join("내 100% 프로젝트").join("media");
    std::fs::create_dir_all(&dir).unwrap();
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=360x640:r=30:d=10",
        "-c:v",
        "mpeg4",
        "-q:v",
        "5",
        dir.join("clip.mp4").to_str().unwrap(),
    ]);
    let r = s
        .api(
            "POST",
            "/api/vfx/pick/start",
            Some(json!({"item": "c1", "atSec": 1.0})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let session = r.json()["session"].as_str().unwrap().to_string();
    let frame = r.json()["frame"].as_str().unwrap().to_string();
    assert_eq!(frame, format!("cache/pick/{session}-frame.png"));
    assert!(
        s.core
            .tmp
            .path()
            .join("내 100% 프로젝트")
            .join(&frame)
            .is_file(),
        "{frame}"
    );
    // A quarter down the middle of the 16:9 frame: a quarter down the middle of the 360×640 picture.
    let p = s
        .api(
            "POST",
            "/api/vfx/pick/point",
            Some(json!({"session": session, "target": {"points": [{"x": 0.5, "y": 0.25, "keep": true}]}})),
        )
        .await;
    assert_eq!(p.status, 200, "{}", p.text());
    let pick: Value = s
        .engine
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(a, _)| a == &["pick".to_string()])
        .map(|(_, l)| serde_json::from_str(l).unwrap())
        .next_back()
        .unwrap();
    assert_eq!(
        pick["points"],
        json!([{"x": 180.0, "y": 160.0, "keep": true}])
    );
    s.api(
        "POST",
        "/api/vfx/pick/stop",
        Some(json!({"session": session})),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pick_session_ends_when_idle() {
    let s = setup().await;
    real_source(&s);
    let session = s
        .api(
            "POST",
            "/api/vfx/pick/start",
            Some(json!({"item": "c1", "idleMs": 200})),
        )
        .await
        .json()["session"]
        .as_str()
        .unwrap()
        .to_string();
    tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    let gone = s
        .api(
            "POST",
            "/api/vfx/pick/point",
            Some(json!({"session": session, "target": {"points": [{"x": 0.5, "y": 0.5}]}})),
        )
        .await;
    assert_eq!(gone.status, 404, "{}", gone.text());
}

/// Final review C2: an effect whose agent run ended while its mask was made changes nothing; the mask is offered.
#[tokio::test(flavor = "multi_thread")]
async fn an_effect_after_its_run_ended_is_only_offered() {
    let s = setup().await;
    s.engine
        .hold
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let before = tracks(&s).await.len();
    let run = s
        .api(
            "POST",
            "/api/runs",
            Some(json!({"actor": agent(), "description": "subject"})),
        )
        .await
        .json()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let r = s
        .api(
            "POST",
            "/api/vfx/subject-on-top",
            Some(json!({"item": "c1", "actor": agent(), "runId": run})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    s.api(
        "POST",
        &format!("/api/runs/{run}/end"),
        Some(json!({"actor": agent()})),
    )
    .await;
    s.engine.gate.add_permits(1);
    assert_eq!(
        job_done(&s, r.json()["id"].as_str().unwrap()).await["state"],
        "done"
    );
    assert!(
        s.clip("c1").await.get("mask").is_none(),
        "nothing put on the clip outside the run"
    );
    assert_eq!(tracks(&s).await.len(), before);
    let offers = s.api("GET", "/api/vfx/offers", None).await.json()["offers"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(offers.len(), 1);
}

/// Final review I5: removal on either clip of a Subject-on-top pair would break the pair; it is refused with a way out.
#[tokio::test(flavor = "multi_thread")]
async fn remove_object_refuses_a_subject_on_top_pair() {
    let s = setup().await;
    effect(
        &s,
        "/api/vfx/subject-on-top",
        json!({"item": "c1", "actor": human()}),
    )
    .await;
    let copy = tracks(&s)
        .await
        .iter()
        .flat_map(|t| t["items"].as_array().unwrap().clone())
        .find(|i| i["linkedTo"] == "c1")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    for item in ["c1", copy.as_str()] {
        let r = s
            .api(
                "POST",
                "/api/vfx/remove-object",
                Some(json!({"item": item, "target": {"what": "cup"}, "actor": agent()})),
            )
            .await;
        assert_eq!(
            (r.status, r.json()["error"]["code"].as_str()),
            (409, Some("LinkedPair")),
            "{}",
            r.text()
        );
        assert!(
            r.json()["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Subject on top"),
            "{}",
            r.text()
        );
    }
}

/// Final review I3: a picking engine that stops answering ends its session instead of holding the tool.
#[tokio::test(flavor = "multi_thread")]
async fn a_hung_pick_ends_its_session() {
    let s = setup().await;
    real_source(&s);
    let session = s
        .api(
            "POST",
            "/api/vfx/pick/start",
            Some(json!({"item": "c1", "timeoutMs": 300})),
        )
        .await
        .json()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let t0 = std::time::Instant::now();
    let r = s.api("POST", "/api/vfx/pick/point", Some(json!({"session": session, "target": {"box": {"x": 0.0, "y": 0.0, "w": 0.1, "h": 0.1}}}))).await;
    assert!(
        t0.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        t0.elapsed()
    );
    assert_eq!(r.status, 502, "{}", r.text());
    let gone = s
        .api(
            "POST",
            "/api/vfx/pick/point",
            Some(json!({"session": session, "target": {"points": [{"x": 0.5, "y": 0.5}]}})),
        )
        .await;
    assert_eq!(gone.status, 404);
    // A new session starts at once.
    let again = s
        .api("POST", "/api/vfx/pick/start", Some(json!({"item": "c1"})))
        .await;
    assert_eq!(again.status, 200, "{}", again.text());
}

// --- deferred minors ----------------------------------------------------------------------------------------

/// Mask settings in a preview request are held to the mask's ranges (a huge grow would exhaust memory).
#[tokio::test(flavor = "multi_thread")]
async fn preview_request_clamps_mask_values() {
    let s = setup().await;
    real_source(&s);
    effect(
        &s,
        "/api/vfx/mask",
        json!({"item": "c1", "method": "cutout", "actor": human()}),
    )
    .await;
    let mask = s.clip("c1").await["mask"]["asset"]
        .as_str()
        .unwrap()
        .to_string();
    let wild = s
        .api(
            "GET",
            &format!("/api/vfx/preview?asset=a1&mask={mask}&invert=0&feather=9999&grow=1000000000"),
            None,
        )
        .await
        .json();
    let sane = s
        .api(
            "GET",
            &format!("/api/vfx/preview?asset=a1&mask={mask}&invert=0&feather=50&grow=20"),
            None,
        )
        .await
        .json();
    assert_eq!(
        wild["path"], sane["path"],
        "out-of-range values are the limits"
    );
}

// --- chains (spec: agent chains): steps that wait for VFX jobs ---------------------------------------------------

async fn chain(s: &Setup, steps: Value) -> (String, String) {
    let r = s
        .api(
            "POST",
            "/api/chains",
            Some(json!({ "label": "vfx", "actor": agent(), "side": "external", "steps": steps })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let v = r.json();
    (
        v["job"]["id"].as_str().unwrap().to_string(),
        v["runId"].as_str().unwrap().to_string(),
    )
}

/// A later step uses what an earlier step's job made.
#[tokio::test(flavor = "multi_thread")]
async fn from_a_job_result() {
    let s = setup().await;
    let (id, _) = chain(
        &s,
        json!([
            { "id": "m", "tool": "make_mask", "args": { "item": "c1", "method": "cutout" } },
            { "tool": "add_marker", "args": { "atSec": 0, "label": { "$from": "m", "path": "mask" } } },
        ]),
    )
    .await;
    let j = job_done(&s, &id).await;
    assert_eq!(j["state"], "done", "{j}");
    let mask = s.clip("c1").await["mask"]["asset"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(j["result"]["steps"][0]["output"]["mask"], mask.as_str());
    let seq = s
        .api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await
        .json();
    assert!(
        seq["markers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["label"] == mask.as_str()),
        "{seq}"
    );
}

/// A step that answers at once (Subject on top of a clip that has a mask) passes its answer on too.
#[tokio::test(flavor = "multi_thread")]
async fn from_an_immediate_answer() {
    let s = setup().await;
    mask_job(
        &s,
        json!({"item": "c1", "method": "cutout", "actor": human()}),
    )
    .await;
    let (id, _) = chain(
        &s,
        json!([
            { "id": "s", "tool": "subject_on_top", "args": { "item": "c1" } },
            { "tool": "add_marker", "args": { "atSec": { "$from": "s", "path": "touched.c1" }, "label": "subject" } },
        ]),
    )
    .await;
    let j = job_done(&s, &id).await;
    assert_eq!(j["state"], "done", "{j}");
    assert!(j["result"]["steps"][0]["jobId"].is_null(), "{j}");
    let v = j["result"]["steps"][0]["output"]["touched"]["c1"]
        .as_f64()
        .unwrap();
    let seq = s
        .api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await
        .json();
    let m = seq["markers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["label"] == "subject")
        .unwrap()
        .clone();
    assert_eq!(m["at"].as_f64().unwrap(), (v * 30.0).round(), "{m}");
}

/// A result that cannot be applied (its clip was deleted) fails the step.
#[tokio::test(flavor = "multi_thread")]
async fn an_offer_fails_the_step() {
    let s = setup().await;
    s.engine
        .hold
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let (id, _) = chain(
        &s,
        json!([
            { "tool": "make_mask", "args": { "item": "c1", "method": "cutout" } },
            { "tool": "add_marker", "args": { "atSec": 0, "label": "after" } },
        ]),
    )
    .await;
    // Another agent (not held by the chain's run) deletes the clip meanwhile.
    for _ in 0..200 {
        let j = s.api("GET", &format!("/api/jobs/{id}"), None).await.json();
        if j["result"]["steps"][0]["jobId"].is_string() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let r = s
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": {"kind": "agent", "name": "other"}, "ops": [{"op": "deleteItem", "sequence": s.seq, "item": "c1"}]})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    s.engine.gate.add_permits(1);
    let j = job_done(&s, &id).await;
    assert_eq!(j["state"], "failed", "{j}");
    assert_eq!(j["result"]["steps"][0]["state"], "failed");
    assert_eq!(j["result"]["steps"][1]["state"], "notRun");
    assert!(j["error"].as_str().unwrap().contains("deleted"), "{j}");
}

/// Stop while a step's job runs: the chain ends at once and the user can edit.
#[tokio::test(flavor = "multi_thread")]
async fn stop_mid_chain_frees_the_user() {
    let s = setup().await;
    s.engine
        .hold
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let (id, run) = chain(
        &s,
        json!([{ "tool": "make_mask", "args": { "item": "c1", "method": "cutout" } }]),
    )
    .await;
    let mut step_job = String::new();
    for _ in 0..200 {
        let j = s.api("GET", &format!("/api/jobs/{id}"), None).await.json();
        if let Some(x) = j["result"]["steps"][0]["jobId"].as_str() {
            step_job = x.to_string();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(!step_job.is_empty());
    // A person waits while the chain works.
    let held = s
        .api("POST", "/api/ops", Some(json!({"actor": human(), "ops": [{"op": "addMarker", "sequence": s.seq, "marker": {"at": 1, "label": "x", "kind": "marker"}}]})))
        .await;
    assert_eq!(held.json()["error"]["code"], "AgentWorking");
    assert_eq!(
        s.api("POST", "/api/agent-work/stop", Some(json!({})))
            .await
            .status,
        200
    );
    let j = job_done(&s, &id).await;
    assert_eq!(j["state"], "cancelled", "{j}");
    assert!(
        j["log"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l == "Stopped by the user"),
        "{j}"
    );
    // The step that was running says it was stopped, not that it never ran.
    assert_eq!(j["result"]["steps"][0]["state"], "stopped", "{j}");
    let h = s.api("GET", "/api/history?summary=1", None).await.json();
    assert!(
        !h["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == run.as_str())
            .unwrap()["endedAt"]
            .is_null()
    );
    s.ops(json!([{"op": "addMarker", "sequence": s.seq, "marker": {"at": 1, "label": "x", "kind": "marker"}}]))
        .await;
    s.engine.gate.add_permits(1);
    assert_eq!(job_done(&s, &step_job).await["state"], "cancelled");
}

/// Another project opened mid-chain: the step fails, the chain stops and says why.
#[tokio::test(flavor = "multi_thread")]
async fn closing_the_project_stops_a_chain() {
    let s = setup().await;
    s.engine
        .hold
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let (id, _) = chain(
        &s,
        json!([
            { "tool": "make_mask", "args": { "item": "c1", "method": "cutout" } },
            { "tool": "add_marker", "args": { "atSec": 0, "label": "after" } },
        ]),
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let other = s.core.tmp.path().join("다른 프로젝트");
    let r = s
        .api(
            "POST",
            "/api/project/create",
            Some(json!({"dir": other, "name": "Other"})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    s.engine.gate.add_permits(1);
    let j = job_done(&s, &id).await;
    assert_eq!(j["state"], "failed", "{j}");
    assert_eq!(j["result"]["steps"][1]["state"], "notRun");
    // It says why, and nothing ran against the other project.
    assert!(
        j["error"]
            .as_str()
            .unwrap()
            .contains("another project was opened"),
        "{j}"
    );
}

/// A chain cancelled while it waits in its lane ends its run, so the user is not held by it.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_queued_chain_ends_its_run() {
    let s = setup().await;
    s.engine
        .hold
        .store(true, std::sync::atomic::Ordering::SeqCst);
    // Four chains fill the chain lane (each waits on a held mask); the fifth waits its turn.
    for _ in 0..4 {
        chain(
            &s,
            json!([{ "tool": "make_mask", "args": { "item": "c1", "method": "cutout" } }]),
        )
        .await;
    }
    let (id, run) = chain(
        &s,
        json!([{ "tool": "add_marker", "args": { "atSec": 0, "label": "x" } }]),
    )
    .await;
    assert_eq!(
        s.api("GET", &format!("/api/jobs/{id}"), None).await.json()["state"],
        "queued"
    );
    s.api("POST", &format!("/api/jobs/{id}/cancel"), Some(json!({})))
        .await;
    let h = s.api("GET", "/api/history?summary=1", None).await.json();
    let r = h["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == run.as_str())
        .unwrap()
        .clone();
    assert!(!r["endedAt"].is_null(), "{r}");
    let w = s.api("GET", "/api/agent-work", None).await.json();
    assert!(
        !w["editing"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["runId"] == run.as_str()),
        "{w}"
    );
    // Let the held masks go.
    s.api("POST", "/api/agent-work/stop", Some(json!({}))).await;
    s.engine.gate.add_permits(8);
}

/// A chain waiting on a step's job sends a job event when something changes, not five times a second.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_chain_is_quiet() {
    let s = setup().await;
    s.engine
        .hold
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let mut ws = s.core.events().await;
    let (id, _) = chain(
        &s,
        json!([{ "tool": "make_mask", "args": { "item": "c1", "method": "cutout" } }]),
    )
    .await;
    // Starting sends a few; then, while the step's job does not move, nothing.
    ws.collect(600).await;
    let events = ws.collect(1500).await;
    let n = events
        .iter()
        .filter(|e| e["type"] == "job" && e["job"]["id"] == id.as_str())
        .count();
    assert!(n <= 1, "{n} chain events in 1.5 s");
    s.api("POST", "/api/agent-work/stop", Some(json!({}))).await;
    s.engine.gate.add_permits(4);
}

/// Subject on top again (a new mask) updates the subject copy instead of adding a second copy and tracks.
#[tokio::test(flavor = "multi_thread")]
async fn subject_on_top_again_reuses_the_copy() {
    let s = setup().await;
    effect(
        &s,
        "/api/vfx/subject-on-top",
        json!({"item": "c1", "actor": human()}),
    )
    .await;
    let first = tracks(&s).await;
    mask_job(
        &s,
        json!({"item": "c1", "method": "cutout", "actor": human()}),
    )
    .await;
    let mask = s.clip("c1").await["mask"]["asset"]
        .as_str()
        .unwrap()
        .to_string();
    effect(
        &s,
        "/api/vfx/subject-on-top",
        json!({"item": "c1", "actor": human()}),
    )
    .await;
    let t = tracks(&s).await;
    assert_eq!(t.len(), first.len(), "no new tracks");
    let copies: Vec<Value> = t
        .iter()
        .flat_map(|x| x["items"].as_array().unwrap().clone())
        .filter(|i| i["linkedTo"] == "c1")
        .collect();
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert_eq!(copies[0]["mask"]["asset"], mask.as_str());
    assert!(s.clip("c1").await.get("mask").is_none());
}

// --- the long-lived engine makes room (model engine spec, Task 7) -------------------------------------------

/// Generates once with Z-Image Turbo, so the core's engine is running and holds its parts.
async fn start_the_engine(s: &Setup) {
    let r = s
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "z-image-turbo", "inputs": {"prompt": "a red fox"}, "actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = job_done(s, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
}

/// Where the first call matching `f` is in the fake's log.
fn first(s: &Setup, f: impl Fn(&[String]) -> bool) -> Option<usize> {
    s.engine
        .calls
        .lock()
        .unwrap()
        .iter()
        .position(|(a, _)| f(a))
}

fn parked(a: &[String]) -> bool {
    a == ["engine", "park"]
}

#[tokio::test(flavor = "multi_thread")]
async fn picking_parks_the_engine_first() {
    let s = setup_with(true).await;
    real_source(&s);
    start_the_engine(&s).await;
    let r = s
        .api(
            "POST",
            "/api/vfx/pick/start",
            Some(json!({"item": "c1", "atSec": 1.0})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let (park, serve) = (
        first(&s, parked),
        first(&s, |a| a.iter().any(|x| x == "serve")),
    );
    assert!(
        park.is_some() && serve.is_some() && park < serve,
        "{:?}",
        s.engine.calls.lock().unwrap()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vfx_job_parks_the_engine_first() {
    let s = setup_with(true).await;
    start_the_engine(&s).await;
    mask_job(&s, json!({"item": "c1", "target": {"points": [{"x": 0.5, "y": 0.5, "keep": true}]}, "method": "select", "atSec": 1.0, "actor": human()})).await;
    let (park, generate) = (
        first(&s, parked),
        first(&s, |a| a.iter().any(|x| x == "generate")),
    );
    assert!(
        park.is_some() && generate.is_some() && park < generate,
        "{:?}",
        s.engine.calls.lock().unwrap()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn subject_on_top_copy_carries_colour_and_effects() {
    let s = setup().await;
    let shake = json!({"id": "e1", "effect": "shake", "on": true,
        "settings": {"at": 0, "length": 6, "strength": 12.0},
        "channels": {"x": [{"f": 0, "v": 0}, {"f": 3, "v": 12}, {"f": 6, "v": 0}]}});
    s.ops(json!([{"op": "setItem", "sequence": s.seq, "item": "c1",
        "patch": {"color": {"exposure": 0.5}, "effects": [shake]}}]))
        .await;
    effect(
        &s,
        "/api/vfx/subject-on-top",
        json!({"item": "c1", "actor": human()}),
    )
    .await;
    let t = tracks(&s).await;
    let vi = t.iter().position(|x| x["id"] == s.v1).unwrap();
    let copy = &t[vi + 2]["items"][0];
    let original = s.clip("c1").await;
    assert_eq!(copy["linkedTo"], "c1");
    assert_eq!(copy["color"], json!({"exposure": 0.5}));
    assert_eq!(copy["color"], original["color"]);
    assert_eq!(copy["effects"][0]["effect"], "shake");
    assert_eq!(copy["effects"], original["effects"]);
}

// --- clip speed (stage 2, task 3) -----------------------------------------------------------------------------

/// Adds clip `c2` on V1 at 200: source `in..out` of a1 played at half speed (its timeline length twice its range).
async fn add_slow_clip(s: &Setup, r#in: i64, out: i64, cut: Option<i64>) {
    let mut c = json!({"id": "c2", "type": "clip", "asset": "a1", "start": 200, "in": r#in, "out": out, "volumeDb": 0,
        "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1},
        "speed": 0.5, "speedFrom": r#in, "duration": 2 * (out - r#in)});
    if let Some(cut) = cut {
        c["speedCut"] = json!(cut);
    }
    s.ops(json!([{"op": "addItem", "sequence": s.seq, "track": s.v1, "item": c}]))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn replace_background_under_a_slowed_clip_lasts_its_timeline_length() {
    let s = setup().await;
    add_slow_clip(&s, 0, 30, None).await;
    s.ops(json!([{"op": "addAsset", "asset": {"id": "bg", "path": "media/sky.png", "kind": "image", "durationFrames": 0, "srcFps": null,
        "width": 1920, "height": 1080, "hasAudio": false, "vfr": false, "proxy": null, "meta": {}}},
        {"op": "addAsset", "asset": {"id": "bgv", "path": "media/sea.mp4", "kind": "video", "durationFrames": 45, "srcFps": 30,
        "width": 1920, "height": 1080, "hasAudio": false, "vfr": false, "proxy": null, "meta": {}}}]))
        .await;
    effect(
        &s,
        "/api/vfx/replace-background",
        json!({"item": "c2", "asset": "bg", "actor": human()}),
    )
    .await;
    let bg = |t: &[Value]| {
        t.iter()
            .flat_map(|x| x["items"].as_array().unwrap().clone())
            .filter(|i| i["start"] == 200 && i["id"] != "c2")
            .map(|i| {
                (
                    i["asset"].as_str().unwrap().to_string(),
                    i["in"].as_i64().unwrap(),
                    i["out"].as_i64().unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(bg(&tracks(&s).await), [("bg".to_string(), 0, 60)]);
    undo_last(&s).await;
    // A video background is capped to its own length.
    effect(
        &s,
        "/api/vfx/replace-background",
        json!({"item": "c2", "asset": "bgv", "actor": human()}),
    )
    .await;
    assert_eq!(bg(&tracks(&s).await), [("bgv".to_string(), 0, 45)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn subject_on_top_of_a_slowed_clip_copies_its_speed() {
    let s = setup().await;
    add_slow_clip(&s, 30, 60, Some(3)).await;
    effect(
        &s,
        "/api/vfx/subject-on-top",
        json!({"item": "c2", "actor": human()}),
    )
    .await;
    let copy = tracks(&s)
        .await
        .iter()
        .flat_map(|x| x["items"].as_array().unwrap().clone())
        .find(|i| i["linkedTo"] == "c2")
        .unwrap();
    let fields = |c: &Value| {
        [
            "start",
            "in",
            "out",
            "speed",
            "speedFrom",
            "speedCut",
            "duration",
        ]
        .map(|k| c[k].clone())
    };
    assert_eq!(fields(&copy), fields(&s.clip("c2").await), "{copy}");
    assert_eq!(copy["speedCut"], 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn remove_object_on_a_slowed_clip_moves_its_map_with_its_range() {
    let s = setup().await;
    real_source(&s);
    // Source 3–5 s at half speed: the cleaned file starts at 2 s (the 1 s handle), so source frames move by 60.
    add_slow_clip(&s, 90, 150, None).await;
    let j = effect(
        &s,
        "/api/vfx/remove-object",
        json!({"item": "c2", "target": {"box": {"x": 0.4, "y": 0.4, "w": 0.2, "h": 0.2}}, "actor": human()}),
    )
    .await;
    assert_eq!(j["result"]["applied"], true, "{j}");
    let c = s.clip("c2").await;
    assert_ne!(c["asset"], "a1");
    assert_eq!(
        (
            c["in"].as_i64(),
            c["out"].as_i64(),
            c["speedFrom"].as_i64(),
            c["duration"].as_i64()
        ),
        (Some(30), Some(90), Some(30), Some(120)),
        "{c}"
    );
}

// --- another project opened while a job waits in the queue ---------------------------------------------------------

/// Puts `body` to `path` while the queue is held, opens a copy of the project (the same clip by the same id), lets the
/// job run there, and opens the project again. Returns the job, the copy's contents and the project's, once it landed.
async fn over_a_switch(s: &Setup, path: &str, body: Value) -> (Value, Value, Value) {
    let dir = s.core.tmp.path().join("내 100% 프로젝트");
    let held = s.core.hold_the_queue().await;
    let r = s.api("POST", path, Some(body)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let copy = s.core.open_a_copy(&dir).await;
    let before = s.core.contents().await;
    held.let_go();
    let job = job_done(s, r.json()["id"].as_str().unwrap()).await;
    s.core.waits_for(&job, &dir, &copy, &before).await;
    let now = s.core.lands_in(&dir, &before).await;
    (job, before, now)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_mask_goes_on_the_clip_of_the_project_it_was_asked_in() {
    let s = setup().await;
    let body = json!({"item": "c1", "method": "cutout", "actor": human()});
    let (job, ..) = over_a_switch(&s, "/api/vfx/mask", body).await;
    let c = s.clip("c1").await;
    let p = s.core.get("/api/project").await.json();
    let mask = &p["project"]["assets"][c["mask"]["asset"].as_str().unwrap()];
    let id = job["id"].as_str().unwrap();
    assert_eq!(mask["path"], format!("generated/{id}/mask.mkv"), "{mask}");
    assert_eq!(s.engine_jobs().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_subject_on_top_goes_in_the_project_it_was_asked_in() {
    let s = setup().await;
    let body = json!({"item": "c1", "actor": human()});
    let (_, before, now) = over_a_switch(&s, "/api/vfx/subject-on-top", body).await;
    let n = |v: &Value| v[1].as_array().unwrap().len();
    assert_eq!(n(&now), n(&before) + 2, "{now}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_removal_changes_the_clip_of_the_project_it_was_asked_in() {
    let s = setup().await;
    real_source(&s);
    let body = json!({"item": "c1", "target": {"what": "cup"}, "actor": human()});
    let (job, ..) = over_a_switch(&s, "/api/vfx/remove-object", body).await;
    let mut c = Value::Null;
    // The cleaned video is imported first, then the clip shows it.
    for _ in 0..1500 {
        c = s.clip("c1").await;
        if c["asset"] != "a1" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let p = s.core.get("/api/project").await.json();
    let clean = &p["project"]["assets"][c["asset"].as_str().unwrap()];
    let id = job["id"].as_str().unwrap();
    assert_eq!(
        clean["path"],
        format!("generated/{id}/clean.mp4"),
        "{clean}"
    );
    assert_eq!((c["in"].as_i64(), c["out"].as_i64()), (Some(30), Some(120)));
}

/// An agent's mask whose run is over by the time its project is opened again is offered, as it is without a switch.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_mask_of_a_run_that_ended_is_offered_in_its_own_project() {
    let s = setup().await;
    let dir = s.core.tmp.path().join("내 100% 프로젝트");
    let run = s
        .api(
            "POST",
            "/api/runs",
            Some(json!({"actor": agent(), "description": "cut out"})),
        )
        .await
        .json();
    let run = run["id"].as_str().unwrap();
    let held = s.core.hold_the_queue().await;
    let body = json!({"item": "c1", "method": "cutout", "actor": agent(), "runId": run});
    let r = s.api("POST", "/api/vfx/mask", Some(body)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let end = format!("/api/runs/{run}/end");
    s.api("POST", &end, Some(json!({"actor": agent()}))).await;
    let copy = s.core.open_a_copy(&dir).await;
    let before = s.core.contents().await;
    held.let_go();
    let job = job_done(&s, r.json()["id"].as_str().unwrap()).await;
    s.core.waits_for(&job, &dir, &copy, &before).await;
    let offers = async || s.core.get("/api/vfx/offers").await.json()["offers"].clone();
    assert_eq!(offers().await, json!([]), "none for the copy's clip");
    s.core.open(&dir).await;
    for _ in 0..1500 {
        if offers().await != json!([]) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let offer = offers().await[0].clone();
    assert_eq!(offer["item"], "c1");
    assert!(s.clip("c1").await.get("mask").is_none());
    // In the copy the offer is not for its clip, though the id is the same.
    s.core.open(&copy).await;
    let apply = format!("/api/vfx/offers/{}/apply", offer["id"].as_str().unwrap());
    let r = s.api("POST", &apply, Some(json!({}))).await;
    assert_eq!(r.status, 409, "{}", r.text());
    s.core.open(&dir).await;
    let r = s.api("POST", &apply, Some(json!({}))).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(s.clip("c1").await["mask"].is_object());
}

/// A chain that still waits as another project is opened does not run its steps there.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_chain_does_nothing_in_another_project() {
    let s = setup().await;
    s.engine
        .hold
        .store(true, std::sync::atomic::Ordering::SeqCst);
    for _ in 0..4 {
        let step = json!([{ "tool": "make_mask", "args": { "item": "c1", "method": "cutout" } }]);
        chain(&s, step).await;
    }
    let marker = json!([{ "tool": "add_marker", "args": { "atSec": 0, "label": "x" } }]);
    let (id, _) = chain(&s, marker).await;
    let dir = s.core.tmp.path().join("내 100% 프로젝트");
    s.core.open_a_copy(&dir).await;
    s.engine.gate.add_permits(4);
    let j = job_done(&s, &id).await;
    assert_eq!(j["state"], "failed", "{j}");
    let why = j["error"].as_str().unwrap();
    assert!(why.contains("another project was opened"), "{j}");
    let seq = s.core.get(&format!("/api/sequence/{}", s.seq)).await.json();
    assert_eq!(seq["markers"].as_array().map_or(0, Vec::len), 0, "{seq}");
}

// --- recordings that stand still ---------------------------------------------------------------------------

/// Slides as `a2`: dark for a second, grey and still for twenty, then bright; a tone from 20 s on. The clip `c2` shows its
/// seconds 20 to 22, so its mask covers 19 to 23.
async fn slides(s: &Setup) {
    let dir = s.core.tmp.path().join("내 100% 프로젝트").join("media");
    std::fs::create_dir_all(&dir).unwrap();
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "color=0x202020:s=64x36:r=30:d=23",
        "-f",
        "lavfi",
        "-i",
        "sine=f=440:r=48000:d=23",
        "-vf",
        "drawbox=enable='between(t,0.99,20.99)':color=0x787878:t=fill,drawbox=enable='gte(t,20.99)':color=0xE0E0E0:t=fill,select='lte(n,30)+gte(n,630)'",
        "-af",
        "volume='gte(t,20)':eval=frame",
        "-fps_mode",
        "vfr",
        "-c:v",
        "mpeg4",
        "-g",
        "15",
        "-c:a",
        "pcm_s16le",
        dir.join("슬라이드.mkv").to_str().unwrap(),
    ]);
    s.ops(json!([
        {"op": "addAsset", "asset": {"id": "a2", "path": "media/슬라이드.mkv", "kind": "video", "durationFrames": 690, "srcFps": 30,
            "width": 64, "height": 36, "hasAudio": true, "vfr": true, "proxy": null, "meta": {}}},
        {"op": "addItem", "sequence": s.seq, "track": s.v1, "item": {"id": "c2", "type": "clip", "asset": "a2", "start": 200, "in": 600, "out": 660,
            "volumeDb": 0, "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}}}
    ]))
    .await;
}

/// What ffmpeg writes to its output for `args`.
fn piped(args: &[&str]) -> Vec<u8> {
    let r = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error"])
        .args(args)
        .arg("-")
        .output()
        .unwrap();
    assert!(
        r.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&r.stderr)
    );
    r.stdout
}

/// How bright the frames are, `d`ark, `g`rey or `b`right, as `<count><letter>` for each run. `input` ends with the file.
fn runs(input: &[&str], filters: &str) -> String {
    let vf = format!("{filters}scale=1:1:flags=area,format=gray");
    let raw = ["-vf", &vf, "-fps_mode", "passthrough", "-f", "rawvideo"];
    let mut out: Vec<(char, usize)> = vec![];
    for v in piped(&[input, &raw].concat()) {
        let c = match v {
            0..=75 => 'd',
            76..=170 => 'g',
            _ => 'b',
        };
        match out.last_mut() {
            Some((l, n)) if *l == c => *n += 1,
            _ => out.push((c, 1)),
        }
    }
    out.iter().map(|(c, n)| format!("{n}{c}")).collect()
}

/// The core tells the engine where to read: the slide that stands there, not the next one.
#[tokio::test(flavor = "multi_thread")]
async fn the_engine_is_told_where_a_slide_begins() {
    let s = setup().await;
    real_source(&s);
    slides(&s).await;
    let ask = |item: &str| json!({"item": item, "target": {"points": [{"x": 0.5, "y": 0.5, "keep": true}]}, "method": "select", "actor": human()});
    mask_job(&s, ask("c2")).await;
    let cutout = json!({"item": "c2", "method": "cutout", "actor": human()});
    mask_job(&s, cutout).await;
    let find = json!({"item": "c2", "query": "cup", "atSec": 7.0});
    let r = s.api("POST", "/api/vfx/find", Some(find)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    mask_job(&s, ask("c1")).await;
    let removal = json!({"item": "c2", "target": {"what": "cup"}, "actor": human()});
    effect(&s, "/api/vfx/remove-object", removal).await;
    let jobs = s.engine_jobs();
    let read = |i: usize| {
        let source = &jobs[i]["inputs"]["source"];
        let r = &source["read"];
        let Some(ss) = r["ss"].as_str() else {
            return "as before".to_string();
        };
        let filters: Vec<&str> = (r["filters"].as_array().unwrap().iter())
            .map(|f| f.as_str().unwrap())
            .collect();
        let input = ["-ss", ss, "-t", r["t"].as_str().unwrap(), "-i"];
        let file = [source["path"].as_str().unwrap()];
        runs(&[&input[..], &file].concat(), &(filters.join(",") + ","))
    };
    let got: Vec<(String, String)> = (0..jobs.len())
        .map(|i| (jobs[i]["runner"].as_str().unwrap().to_string(), read(i)))
        .collect();
    let want = [
        ("sam-mask", "60g60b"),
        ("matte", "60g60b"),
        // Its eleventh frame: still the slide.
        ("detect", "1g"),
        // Pictures that come evenly.
        ("sam-mask", "as before"),
        // The removal: found (in the middle, where the next slide begins), followed, painted out.
        ("detect", "1b"),
        ("sam-mask", "60g60b"),
        ("inpaint", "60g60b"),
    ]
    .map(|(a, b)| (a.to_string(), b.to_string()));
    assert_eq!(got, want);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_masked_preview_shows_the_slide_that_stands_there() {
    let s = setup().await;
    slides(&s).await;
    mask_job(
        &s,
        json!({"item": "c2", "method": "cutout", "actor": human()}),
    )
    .await;
    let mask = s.clip("c2").await["mask"]["asset"].clone();
    let mask = mask.as_str().unwrap();
    let url = format!("/api/vfx/preview?asset=a2&mask={mask}&invert=0&feather=0&grow=0");
    let r = s.api("GET", &url, None).await.json();
    let j = job_done(&s, r["job"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let dir = s.core.tmp.path().join("내 100% 프로젝트");
    let file = dir.join(r["path"].as_str().unwrap());
    let file = file.to_str().unwrap();
    assert_eq!(runs(&["-i", file], ""), "60g60b");
    // Its sound is that of the same seconds: the tone comes after one.
    let pcm = piped(&["-i", file, "-ac", "1", "-ar", "8000", "-f", "s16le"]);
    let loud: Vec<bool> = (pcm.as_chunks::<2>().0.chunks(800))
        .map(|c| {
            c.iter()
                .any(|b| i16::from_le_bytes(*b).unsigned_abs() > 500)
        })
        .collect();
    assert_eq!(
        loud.iter().position(|l| *l).map(|n| n / 2),
        Some(5),
        "{loud:?}"
    );
}
