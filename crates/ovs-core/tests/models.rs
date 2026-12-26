//! The generator over HTTP (Open-VFX-Studio-dev specs/2026-12-07-generator-design.md): the model list with status, a
//! one-click install (uv, Python env, PyTorch for the GPU, packages, model files) and a generation, all with a fake
//! engine: no Python, GPU or download is used.
use crate::common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use common::*;
use ovs_core::models::Models;
use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Plays nvidia-smi, uv and the engine. Records each call with what it got on stdin.
/// (program, args, stdin) of one spawn.
pub(crate) type Call = (String, Vec<String>, String);
pub(crate) type Download = Box<dyn Fn(&Value, &std::path::Path) + Send>;
/// (args, env set, env names removed) of one spawn.
pub(crate) type EnvCall = (Vec<String>, Vec<(String, String)>, Vec<String>);

/// What a run of the fake engine makes: its kind and its bytes.
type Made = (String, Vec<u8>);

#[derive(Default)]
pub(crate) struct FakeEngine {
    pub(crate) calls: Arc<Mutex<Vec<Call>>>,
    pub(crate) envs: Arc<Mutex<Vec<EnvCall>>>,
    /// What the environment has (`uv pip freeze`), and whether `uv pip check` finds that it does not go together.
    freeze: Arc<Mutex<(String, bool)>>,
    /// The versions each install was told to keep (`--constraint`).
    constraints: Arc<Mutex<Vec<String>>>,
    /// What a download does with the files it is asked for and the cache folder; none: nothing.
    pub(crate) download: Arc<Mutex<Option<Download>>>,
    /// What a run makes, its kind and the file's bytes; none: captions.
    made: Arc<Mutex<Option<Made>>>,
}

impl FakeEngine {
    pub(crate) fn makes(&self, what: Option<(&str, Vec<u8>)>) {
        *self.made.lock().unwrap() = what.map(|(kind, bytes)| (kind.to_string(), bytes));
    }
}

struct Done(Option<tokio::sync::oneshot::Receiver<i32>>);
impl ChildProc for Done {
    fn wait(&mut self) -> BoxFuture<'_, std::io::Result<Option<i32>>> {
        Box::pin(async move {
            // Waited on again after a kill: it is gone.
            let Some(r) = self.0.take() else {
                return Ok(Some(1));
            };
            Ok(Some(r.await.unwrap_or(1)))
        })
    }
    fn start_kill(&mut self) -> std::io::Result<()> {
        // Gone at once, as a real one: also when the kill comes before the first wait.
        self.0 = None;
        Ok(())
    }
}

impl Spawner for FakeEngine {
    fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<Spawned> {
        let program = spec.program.to_string_lossy().to_string();
        let args: Vec<String> = spec
            .args
            .iter()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        let args = with_requirements(args);
        if let Some(at) = args.iter().position(|a| a == "--constraint") {
            let text = std::fs::read_to_string(&args[at + 1]).unwrap();
            self.constraints.lock().unwrap().push(text);
        }
        let env: Vec<(String, String)> = spec
            .env
            .iter()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().to_string(),
                    v.to_string_lossy().to_string(),
                )
            })
            .collect();
        let removed: Vec<String> = spec
            .env_remove
            .iter()
            .map(|k| k.to_string_lossy().to_string())
            .collect();
        self.envs
            .lock()
            .unwrap()
            .push((args.clone(), env.clone(), removed));
        let (mut out_w, out_r) = tokio::io::duplex(1 << 16);
        let (in_w, mut in_r) = tokio::io::duplex(1 << 16);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let log = self.calls.clone();
        let freeze = self.freeze.clone();
        let download = self.download.clone();
        let made = self.made.lock().unwrap().clone();
        let (p, a) = (program.clone(), args.clone());
        if a.last().map(String::as_str) == Some("engine") {
            tokio::spawn(play_engine(p, a, in_r, out_w, tx, log));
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
            if a.iter()
                .any(|x| x == "fetch" || x == "generate" || x == "smoke")
            {
                let _ = in_r.read_to_string(&mut stdin).await;
            }
            log.lock()
                .unwrap()
                .push((p.clone(), a.clone(), stdin.clone()));
            let say = |s: String| {
                let mut s = s;
                s.push('\n');
                s
            };
            let mut out = String::new();
            let bring = || {
                if let Some(d) = &*download.lock().unwrap() {
                    let job: Value = serde_json::from_str(&stdin).unwrap();
                    let hf = env.iter().find(|(k, _)| k == "HF_HOME").unwrap();
                    d(&job["files"], std::path::Path::new(&hf.1));
                }
            };
            let code = if p == "nvidia-smi" {
                out.push_str(&say("NVIDIA Test GPU, 24576".into()));
                0
            } else if a.first().map(String::as_str) == Some("venv") {
                // uv venv <dir>: make the env's python appear.
                let env = PathBuf::from(a.last().unwrap());
                let py = if cfg!(windows) {
                    env.join("Scripts").join("python.exe")
                } else {
                    env.join("bin").join("python")
                };
                std::fs::create_dir_all(py.parent().unwrap()).unwrap();
                std::fs::write(&py, "").unwrap();
                0
            } else if a.first().map(String::as_str) == Some("pip") {
                let (text, clash) = freeze.lock().unwrap().clone();
                match a[1].as_str() {
                    "freeze" => out.push_str(&text),
                    "install" => out.push_str(&say("Installed 3 packages".into())),
                    _ => {}
                }
                i32::from(a[1] == "check" && clash)
            } else if a.iter().any(|x| x == "smoke") {
                if stdin.contains("slow-smoke/") {
                    // A trial that takes long (cancelled by the test).
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                }
                if stdin.contains("fail-smoke/") {
                    out.push_str(&say(
                        json!({"error": "CUDA error: no kernel image"}).to_string()
                    ));
                    1
                } else {
                    out.push_str(&say(json!({"result": {"ok": true}}).to_string()));
                    0
                }
            } else if a.iter().any(|x| x == "fetch") && stdin.contains("refuse-") {
                // Hugging Face refusing a file: a structured error (what the engine's fetch says), no raw text.
                let (repo, status) = if stdin.contains("refuse-401/") {
                    ("refuse-401/gated", 401)
                } else {
                    ("refuse-403/gated", 403)
                };
                out.push_str(&say(json!({
                    "error": format!("Hugging Face refused {repo} ({status})"),
                    "gated": {"repo": repo, "status": status}
                })
                .to_string()));
                1
            } else if a.iter().any(|x| x == "fetch") && stdin.contains("fail/") {
                bring();
                out.push_str(&say(json!({"error": "disk full"}).to_string()));
                1
            } else if a.iter().any(|x| x == "fetch") {
                // A download library may print what it was sent: the core must not let a token into the log.
                if let Some((_, tok)) = env.iter().find(|(k, _)| k == "HF_TOKEN") {
                    out.push_str(&say(format!("Authorization: Bearer {tok}")));
                }
                bring();
                out.push_str(&say(json!({"progress": 0.5}).to_string()));
                out.push_str(&say(json!({"message": "model files ready"}).to_string()));
                0
            } else if a.iter().any(|x| x == "generate")
                && stdin.contains("\"diffusers-text-to-image\"")
            {
                // The old text-to-image runner: a picture.
                let job: Value = serde_json::from_str(&stdin).unwrap();
                let dir = PathBuf::from(job["out"].as_str().unwrap());
                std::fs::write(dir.join("image.png"), PNG).unwrap();
                out.push_str(&say(
                    json!({"result": {"kind": "image", "files": ["image.png"]}}).to_string(),
                ));
                0
            } else if a.iter().any(|x| x == "generate") {
                let job: Value = serde_json::from_str(&stdin).unwrap();
                assert!(PathBuf::from(job["out"].as_str().unwrap()).is_dir());
                out.push_str(&say(json!({"progress": 0.3}).to_string()));
                if let Some((kind, bytes)) = made {
                    let dir = PathBuf::from(job["out"].as_str().unwrap());
                    std::fs::write(dir.join("made.bin"), bytes).unwrap();
                    out.push_str(&say(
                        json!({"result": {"kind": kind, "files": ["made.bin"]}}).to_string(),
                    ));
                } else if job["inputs"]["language"] == "ko" {
                    // Two of whisper's windows: the second one's lines start before and with the first one's.
                    out.push_str(&say(json!({"result": {"kind": "captions", "segments": [
                        {"start": 25.0, "end": 29.0, "text": "세 번째"},
                        {"start": 20.0, "end": 24.0, "text": "첫 번째"},
                        {"start": 20.0, "end": 26.0, "text": "두 번째"}
                    ]}})
                    .to_string()));
                } else if job["inputs"]["language"] == "en" {
                    // With each word's times, as OVS's own runner gives them.
                    out.push_str(&say(json!({"result": {"kind": "captions", "segments": [
                        {"start": 0.5, "end": 3.0, "text": "One two three four.", "words": [
                            {"start": 0.5, "end": 1.0, "text": " One"}, {"start": 1.0, "end": 1.5, "text": " two"},
                            {"start": 2.0, "end": 2.5, "text": " three"}, {"start": 2.5, "end": 3.0, "text": " four."}]},
                        {"start": 4.0, "end": 5.0, "text": "Five six.", "words": [
                            {"start": 4.0, "end": 4.5, "text": " Five"}, {"start": 4.5, "end": 5.0, "text": " six."}]}
                    ]}})
                    .to_string()));
                } else {
                    out.push_str(&say(json!({"result": {"kind": "captions", "segments": [
                        {"start": 0.0, "end": 1.5, "text": "Hello there."},
                        {"start": 1.5, "end": 3.0, "text": "  "},
                        {"start": 3.0, "end": 4.0, "text": "Bye."}
                    ]}})
                    .to_string()));
                }
                0
            } else {
                1
            };
            let _ = out_w.write_all(out.as_bytes()).await;
            drop(out_w);
            drop(in_r);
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

/// A 1×1 PNG, what the fake engine "generates".
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

/// The long-lived engine (`python -m ovs_engine engine`): `{"ready":true}`, then one answer per request line, each
/// request recorded as a call (its line as the stdin).
async fn play_engine(
    p: String,
    a: Vec<String>,
    in_r: tokio::io::DuplexStream,
    mut out_w: tokio::io::DuplexStream,
    tx: tokio::sync::oneshot::Sender<i32>,
    log: Arc<Mutex<Vec<Call>>>,
) {
    use tokio::io::AsyncBufReadExt;
    let say = |v: Value| format!("{v}\n");
    let _ = out_w
        .write_all(say(json!({"ready": true})).as_bytes())
        .await;
    let mut lines = tokio::io::BufReader::new(in_r).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        log.lock()
            .unwrap()
            .push((p.clone(), a.clone(), line.clone()));
        let family = req["family"].as_str().unwrap_or_default().to_string();
        let answer = match req["op"].as_str().unwrap_or_default() {
            // A family that does not run here (but in FP8), and one whose run takes long (until cancelled).
            "run"
                if family.contains("fail-trial")
                    && req["pick"]["transformer"]["variant"] != "fp8" =>
            {
                json!({"id": req["id"], "error": "CUDA error: no kernel image"})
            }
            "run" if family.contains("slow-trial") => continue,
            "cancel" => json!({"id": req["id"], "error": "cancelled"}),
            // A video run: a real (tiny) video, so it is judged as one.
            "run" if req["inputs"]["frames"].is_number() => {
                let out = PathBuf::from(req["out"].as_str().unwrap());
                let ffmpeg = ovs_media::ffmpeg_path().unwrap();
                let made = std::process::Command::new(ffmpeg)
                    .args(["-nostdin", "-y", "-loglevel", "error", "-f", "lavfi", "-i"])
                    .args([
                        "color=c=red:s=32x32:d=0.5",
                        "-c:v",
                        "mpeg4",
                        "-pix_fmt",
                        "yuv420p",
                    ])
                    .arg(out.join("video.mp4"))
                    .status()
                    .unwrap();
                assert!(made.success());
                json!({"id": req["id"], "result": {"kind": "video", "files": ["video.mp4"]}})
            }
            // A run held until the test puts a `go` file in its folder (to change the open project meanwhile).
            "run" if req["inputs"]["prompt"] == "wait for go" => {
                let out = PathBuf::from(req["out"].as_str().unwrap());
                while !out.join("go").exists() {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
                std::fs::write(out.join("image.png"), PNG).unwrap();
                json!({"id": req["id"], "result": {"kind": "image", "files": ["image.png"]}})
            }
            "run" => {
                let out = PathBuf::from(req["out"].as_str().unwrap());
                std::fs::write(out.join("image.png"), PNG).unwrap();
                json!({"id": req["id"], "result": {"kind": "image", "files": ["image.png"]}})
            }
            "status" => json!({"status": {"parts": [], "vramFreeGb": null, "ramGb": 16.0}}),
            "park" => json!({"parked": true}),
            "unload" => json!({"unloaded": true}),
            "quit" => break,
            _ => continue,
        };
        let _ = out_w.write_all(say(answer).as_bytes()).await;
    }
    drop(out_w);
    let _ = tx.send(0);
}

/// A recipes folder with one captions model taking an audio/video asset.
fn recipes() -> Tmp {
    let t = Tmp::new("ovs-recipes-");
    let dir = t.path().join("whisper-test");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("recipe.json"),
        json!({
            "id": "whisper-test", "name": "Whisper test", "kind": "captions", "capabilities": ["speech-to-text"],
            "license": "MIT", "commercial": true, "reviewed": true, "vramGb": 6, "diskGb": 2,
            "platforms": {"windows-nvidia": "works", "linux-nvidia": "works"},
            "python": {"packages": ["transformers==4.0"], "torch": true},
            "files": [{"repo": "openai/whisper-large-v3-turbo"}],
            "inputs": [
                {"id": "audio", "type": "asset", "label": "Audio", "required": true, "accepts": ["audio", "video"]},
                {"id": "language", "type": "choice", "label": "Language", "options": ["auto", "en", "ko"], "default": "auto"}
            ],
            "output": "captions",
            "runner": "asr",
            "repo": "openai/whisper-large-v3-turbo"
        })
        .to_string(),
    )
    .unwrap();
    t
}

pub(crate) struct Setup {
    secrets: Arc<ovs_core::secrets::MemorySecrets>,
    pub(crate) core: Core,
    pub(crate) engine: Arc<FakeEngine>,
    recipes: Tmp,
    pub(crate) models: Arc<Models>,
    seq: String,
}

/// Hugging Face as canned JSON: the first entry whose key is in the URL answers; `None` = a failed request.
/// A 40-hex commit id for a repository, as Hugging Face gives one.
fn sha_of(id: &str) -> String {
    use sha2::Digest;
    let h = sha2::Sha256::digest(id.as_bytes());
    h.iter().map(|b| format!("{b:02x}")).collect::<String>()[..40].to_string()
}

/// The hub, with one repository's commit moved on (new code upstream) when `sha` is set.
struct Moving {
    inner: FakeHub,
    repo: &'static str,
    sha: Mutex<Option<String>>,
}
impl ovs_core::agent_install::Fetch for Moving {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        let body = self.inner.get(url)?;
        match self.sha.lock().unwrap().clone() {
            Some(sha) if url.contains(&format!("api/models/{}", self.repo)) => {
                let mut v: Value = serde_json::from_slice(&body).unwrap();
                v["sha"] = json!(sha);
                Ok(serde_json::to_vec(&v).unwrap())
            }
            _ => Ok(body),
        }
    }
}

struct FakeHub(Vec<(&'static str, Option<Value>)>);
impl ovs_core::agent_install::Fetch for FakeHub {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        for (k, v) in &self.0 {
            if url.contains(k) {
                return v
                    .as_ref()
                    .map(|v| serde_json::to_vec(v).unwrap())
                    .ok_or_else(|| std::io::Error::other("503"));
            }
        }
        Err(std::io::Error::other(format!("no canned answer for {url}")))
    }
}

async fn setup() -> Setup {
    setup_with(Arc::new(FakeHub(vec![]))).await
}

pub(crate) async fn setup_with(fetch: Arc<dyn ovs_core::agent_install::Fetch>) -> Setup {
    let rec = recipes();
    let dir = rec.path().to_path_buf();
    setup_in(rec, dir, fetch).await
}

/// [`setup_with`] on a recipes folder `rec` holds (at `recipes_dir`; families are read from `../families`).
pub(crate) async fn setup_in(
    rec: Tmp,
    recipes_dir: PathBuf,
    fetch: Arc<dyn ovs_core::agent_install::Fetch>,
) -> Setup {
    setup_store(rec, recipes_dir, fetch, false).await
}

/// [`setup_in`], with a keychain that refuses to store when `read_only` (the entries a test wrote stay readable).
async fn setup_store(
    rec: Tmp,
    recipes_dir: PathBuf,
    fetch: Arc<dyn ovs_core::agent_install::Fetch>,
    read_only: bool,
) -> Setup {
    let engine = Arc::new(FakeEngine::default());
    let home = Tmp::new("ovs-home-");
    let models = Arc::new(crate::common::models(
        recipes_dir,
        PathBuf::from("engine"),
        home.path().to_path_buf(),
        engine.clone(),
        fetch,
        None,
    ));
    // OVS's uv is "already downloaded" so the install never fetches it.
    let uv = models.paths.uv();
    std::fs::create_dir_all(uv.parent().unwrap()).unwrap();
    std::fs::write(&uv, "").unwrap();
    let secrets = Arc::new(ovs_core::secrets::MemorySecrets::default());
    let core = Core::boot_with(Boot {
        home: Some(home),
        models: Some(models.clone()),
        secrets: Some(if read_only {
            Arc::new(ReadOnly(secrets.clone()))
        } else {
            secrets.clone()
        }),
        ..Default::default()
    })
    .await;
    let dir = core.tmp.path().join("proj");
    assert_eq!(
        core.api(
            "POST",
            "/api/project/create",
            Some(json!({"dir": dir.to_string_lossy(), "name": "P"}))
        )
        .await
        .status,
        200
    );
    let r = core
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": [{"op": "addAsset", "asset": asset_json()}]})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let seq = core.api("GET", "/api/project", None).await.json()["project"]["mainSequence"]
        .as_str()
        .unwrap()
        .to_string();
    Setup {
        secrets,
        core,
        engine,
        recipes: rec,
        models,
        seq,
    }
}

/// Waits up to 15 s (a loaded machine, right after a build, is slow).
pub(crate) async fn job_done(core: &Core, id: &str) -> Value {
    for _ in 0..1500 {
        let j = core
            .api("GET", &format!("/api/jobs/{id}"), None)
            .await
            .json();
        if ["done", "failed", "cancelled"].contains(&j["state"].as_str().unwrap_or("")) {
            return j;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("job {id} did not end");
}

#[tokio::test(flavor = "multi_thread")]
async fn lists_models_with_whether_they_are_installed_and_fit_this_gpu() {
    let s = setup().await;
    let r = s.core.api("GET", "/api/models", None).await.json();
    assert_eq!(
        r["gpu"],
        json!({"vendor": "nvidia", "name": "NVIDIA Test GPU", "vramGb": 24.0})
    );
    let m = &r["models"][0];
    assert_eq!(
        (
            m["id"].as_str(),
            m["installed"].as_bool(),
            m["fit"].as_str()
        ),
        (Some("whisper-test"), Some(false), Some("fits"))
    );
    assert_eq!(m["inputs"][0]["accepts"], json!(["audio", "video"]));
}

/// A job the user started still lands while an agent works: only the user's direct edits wait.
#[tokio::test(flavor = "multi_thread")]
async fn the_users_generation_lands_while_an_agent_works() {
    let s = setup().await;
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    job_done(&s.core, job["id"].as_str().unwrap()).await;
    s.core
        .api(
            "POST",
            "/api/runs",
            Some(json!({"actor": agent(), "description": "busy"})),
        )
        .await;
    let r = s
        .core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "whisper-test", "inputs": {"audio": "av"}, "actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["result"]["captions"], 2, "{done}");
}

/// Puts the clip `av` on the main sequence at `start`, from its frame `from`.
async fn place_av(s: &Setup, start: i64, from: i64) {
    let seq = s
        .core
        .api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await
        .json();
    let mut tracks = seq["tracks"].as_array().unwrap().iter();
    let video = tracks.find(|t| t["kind"] == "video").unwrap();
    let r = s
        .core
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": [{"op": "addItem", "sequence": s.seq, "track": video["id"], "item": {
                "type": "clip", "start": start, "asset": "av", "in": from, "out": from + 200, "volumeDb": 0,
                "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}}}]})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

/// Runs whisper-test on `av` for `actor`: the job's result, and how many items each caption track then has.
async fn transcribe(s: &Setup, actor: Value) -> (Value, Vec<usize>) {
    let r = s
        .core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "whisper-test", "inputs": {"audio": "av"}, "actor": actor})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    let seq = s
        .core
        .api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await
        .json();
    let tracks = seq["tracks"].as_array().unwrap().iter();
    let counts = tracks
        .filter(|t| t["kind"] == "caption")
        .map(|t| t["items"].as_array().unwrap().len())
        .collect();
    (done["result"].clone(), counts)
}

/// An agent that listens to a take (every voice line it makes is checked this way) gets the words. They went on the
/// timeline at 0 before, one more caption track each time: projects had 91 of them.
#[tokio::test(flavor = "multi_thread")]
async fn an_agents_transcript_of_what_is_not_on_the_timeline_stays_off_it() {
    let s = setup().await;
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    job_done(&s.core, job["id"].as_str().unwrap()).await;
    let (before, none) = {
        let seq = s
            .core
            .api("GET", &format!("/api/sequence/{}", s.seq), None)
            .await
            .json();
        let tracks = seq["tracks"].as_array().unwrap().iter();
        let n = tracks.filter(|t| t["kind"] == "caption").count();
        (n, vec![0; n])
    };
    for _ in 0..2 {
        let (r, on) = transcribe(&s, agent()).await;
        assert_eq!((&r["captions"], on), (&json!(0), none.clone()));
        assert_eq!(
            r["lines"],
            json!([{"startSec": 0.0, "endSec": 1.5, "text": "Hello there."}, {"startSec": 3.0, "endSec": 4.0, "text": "Bye."}])
        );
        assert!(r["note"].as_str().unwrap().contains("not on the"), "{r}");
    }
    // A person who asks for captions gets them, on the timeline.
    let (r, on) = transcribe(&s, human()).await;
    assert_eq!(r["captions"], 2);
    assert_eq!(on.iter().sum::<usize>(), 2);
    assert!(on.len() <= before.max(1));
}

/// Captions of one clip twice, by an agent: the new ones take the old ones' place, on the same track.
#[tokio::test(flavor = "multi_thread")]
async fn an_agents_second_captions_of_a_clip_do_not_make_a_track() {
    let s = setup().await;
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    job_done(&s.core, job["id"].as_str().unwrap()).await;
    place_av(&s, 300, 0).await;
    let (r, first) = transcribe(&s, agent()).await;
    assert_eq!(r["captions"], 2, "{r}");
    assert_eq!(first.iter().sum::<usize>(), 2);
    assert!(r.get("replaced").is_none(), "{r}");
    let (r, second) = transcribe(&s, agent()).await;
    assert_eq!(
        (&r["captions"], &r["replaced"], &second),
        (&json!(2), &json!(2), &first)
    );
}

/// The caption tracks of the main sequence: each line's id, start and text.
async fn caption_tracks(s: &Setup) -> Vec<Vec<(String, i64, String)>> {
    let path = format!("/api/sequence/{}", s.seq);
    let seq = s.core.api("GET", &path, None).await.json();
    let tracks = seq["tracks"].as_array().unwrap().iter();
    let line = |i: &Value| {
        let text = |k: &str| i[k].as_str().unwrap().to_string();
        (text("id"), i["start"].as_i64().unwrap(), text("text"))
    };
    tracks
        .filter(|t| t["kind"] == "caption")
        .map(|t| t["items"].as_array().unwrap().iter().map(line).collect())
        .collect()
}

/// "From speech" for `av` with more in the request: the job's result.
async fn from_speech(s: &Setup, actor: Value, more: Value) -> Value {
    let mut b = json!({"model": "whisper-test", "inputs": {"audio": "av", "language": "en"}, "actor": actor});
    b.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    let r = s.core.post("/api/generate", b).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    done["result"].clone()
}

async fn by_hand(s: &Setup, ops: Value) {
    let r = s
        .core
        .post("/api/ops", json!({"actor": human(), "ops": ops}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

/// "From speech" again for the same clips: the lines it wrote before make room on their track, and one undo brings
/// them back. What lies elsewhere stays.
#[tokio::test(flavor = "multi_thread")]
async fn captions_from_speech_again_take_the_old_ones_place() {
    let s = with_clips(&[("video", json!({"start": 300, "in": 0, "out": 200}))]).await;
    let r = from_speech(&s, human(), json!({})).await;
    let track = r["track"].clone();
    by_hand(&s, json!([{"op": "addItem", "sequence": s.seq, "track": track, "item":
        {"type": "caption", "id": "title", "start": 0, "duration": 60, "text": "Title", "style": "default"}}])).await;
    let before = caption_tracks(&s).await;
    let r = from_speech(&s, human(), json!({})).await;
    assert_eq!(
        (&r["captions"], &r["replaced"], &r["track"]),
        (&json!(2), &json!(2), &track)
    );
    let now = caption_tracks(&s).await;
    let texts = |all: &[Vec<(String, i64, String)>]| -> Vec<Vec<(i64, String)>> {
        let line = |l: &(String, i64, String)| (l.1, l.2.clone());
        all.iter().map(|t| t.iter().map(line).collect()).collect()
    };
    assert_eq!(texts(&now), texts(&before));
    assert_eq!(now.iter().flatten().count(), 3);
    assert_ne!(now, before, "they are new lines");
    let h = s.core.get("/api/history?summary=1").await.json();
    let last = h["entries"].as_array().unwrap().last().unwrap()["id"].clone();
    let undo = json!({"entryId": last, "actor": human()});
    let u = s.core.post("/api/undo", undo).await;
    assert_eq!(u.status, 200, "{}", u.text());
    assert_eq!(caption_tracks(&s).await, before);
}

/// A line somebody changed is theirs: it goes only when the request says so.
#[tokio::test(flavor = "multi_thread")]
async fn captions_somebody_changed_go_only_when_asked() {
    let s = with_clips(&[("video", json!({"start": 300, "in": 0, "out": 200}))]).await;
    from_speech(&s, human(), json!({})).await;
    let mine = caption_tracks(&s).await.concat()[0].0.clone();
    by_hand(
        &s,
        json!([{"op": "setItem", "sequence": s.seq, "item": mine, "patch": {"text": "Mine"}}]),
    )
    .await;
    let before = caption_tracks(&s).await;
    let has = |all: &[Vec<(String, i64, String)>]| all.iter().flatten().any(|l| l.0 == mine);

    // An agent that did not say gets the lines, and is told to ask.
    let r = from_speech(&s, agent(), json!({})).await;
    assert_eq!(r["captions"], 0, "{r}");
    let note = r["note"].as_str().unwrap();
    assert!(
        note.contains("1 caption stands") && note.contains("Ask the user"),
        "{note}"
    );
    assert_eq!(r["lines"].as_array().unwrap().len(), 2);
    assert_eq!(caption_tracks(&s).await, before);

    // Both stay.
    let r = from_speech(&s, agent(), json!({"typed": "newTrack"})).await;
    assert_eq!((&r["captions"], r.get("replaced")), (&json!(2), None));
    let now = caption_tracks(&s).await;
    assert_eq!(now.len(), before.len() + 1);
    assert_eq!(now[..before.len()], before[..]);

    // A person whose request says nothing keeps it too.
    let r = from_speech(&s, human(), json!({})).await;
    assert_eq!(r["replaced"], 3, "{r}");
    assert!(has(&caption_tracks(&s).await));

    let r = from_speech(&s, human(), json!({"typed": "replace"})).await;
    assert_eq!((&r["captions"], &r["replaced"]), (&json!(2), &json!(3)));
    let now = caption_tracks(&s).await;
    assert!(!has(&now) && now.iter().flatten().count() == 2, "{now:?}");

    for bad in [
        json!({"typed": "all"}),
        json!({"typed": "replace", "wordsOf": "x"}),
    ] {
        let mut b = json!({"model": "whisper-test", "inputs": {"audio": "av"}, "actor": human()});
        b.as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        let r = s.core.post("/api/generate", b).await;
        assert_eq!(r.status, 400, "{}", r.text());
        assert!(r.text().contains("typed"), "{}", r.text());
    }
}

/// Two files that speak at the same time do not take each other's captions; those of a file nobody hears there any more
/// (its clip got a cleaned sound) make room.
#[tokio::test(flavor = "multi_thread")]
async fn captions_of_another_file_that_speaks_there_stay() {
    for (heard, replaced) in [("av", None), ("gone", Some(1))] {
        let s = with_clips(&[("video", json!({"start": 0, "in": 0, "out": 200}))]).await;
        by_hand(&s, json!([
            {"op": "addTrack", "sequence": s.seq, "kind": "caption", "name": "K", "id": "k"},
            {"op": "addItem", "sequence": s.seq, "track": "k", "item": {"type": "caption", "id": "theirs", "start": 0,
                "duration": 200, "text": "Theirs", "style": "default", "heard": "gone"}},
        ])).await;
        if heard == "av" {
            // The other file speaks there too.
            let r = s.core.api("GET", "/api/project", None).await.json();
            let mut other = r["project"]["assets"]["av"].clone();
            other["id"] = json!("gone");
            by_hand(&s, json!([
                {"op": "addAsset", "asset": other},
                {"op": "addTrack", "sequence": s.seq, "kind": "audio", "name": "B", "id": "b"},
                {"op": "addItem", "sequence": s.seq, "track": "b", "item": {"type": "clip", "asset": "gone", "start": 0,
                    "in": 0, "out": 200, "volumeDb": 0, "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}}},
            ])).await;
        }
        let r = from_speech(&s, human(), json!({})).await;
        assert_eq!(r.get("replaced").and_then(Value::as_i64), replaced, "{r}");
        let all = caption_tracks(&s).await.concat();
        assert_eq!(all.iter().any(|l| l.0 == "theirs"), replaced.is_none());
    }
}

/// A project whose main sequence has `clips` of the file `av` (each `[track kind, item fields]`), whisper-test
/// installed.
async fn with_clips(clips: &[(&str, Value)]) -> Setup {
    let s = setup().await;
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    job_done(&s.core, job["id"].as_str().unwrap()).await;
    let mut ops = vec![];
    for (i, (kind, fields)) in clips.iter().enumerate() {
        // Each on a track of its own, so they may lie at the same time.
        let track = format!("tk{i}");
        ops.push(
            json!({"op": "addTrack", "sequence": s.seq, "kind": kind, "name": track, "id": track}),
        );
        let mut item = json!({"id": format!("clip{i}"), "type": "clip", "asset": "av", "volumeDb": 0,
            "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}});
        for (k, v) in fields.as_object().unwrap() {
            item[k] = v.clone();
        }
        ops.push(json!({"op": "addItem", "sequence": s.seq, "track": track, "item": item}));
    }
    let r = s
        .core
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": ops})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    s
}

/// Captions of `av` with word times for `actor`: the job's result, and the captions now on the main sequence.
async fn caption(s: &Setup, actor: Value) -> (Value, Vec<(i64, i64, String)>) {
    let r = s
        .core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "whisper-test", "inputs": {"audio": "av", "language": "en"}, "actor": actor})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    let path = format!("/api/sequence/{}", s.seq);
    let seq = s.core.api("GET", &path, None).await.json();
    let on = seq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["kind"] == "caption")
        .flat_map(|t| t["items"].as_array().unwrap().clone())
        .map(|i| {
            (
                i["start"].as_i64().unwrap(),
                i["duration"].as_i64().unwrap(),
                i["text"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    (done["result"].clone(), on)
}

fn said(lines: &[(i64, i64, &str)]) -> Vec<(i64, i64, String)> {
    lines
        .iter()
        .map(|(s, d, t)| (*s, *d, t.to_string()))
        .collect()
}

/// Captions follow every clip of the file, not only the first, and say only what each clip plays.
#[tokio::test(flavor = "multi_thread")]
async fn captions_follow_a_clip_that_was_cut_in_two() {
    let s = with_clips(&[
        ("video", json!({"start": 300, "in": 0, "out": 50})),
        ("video", json!({"start": 400, "in": 50, "out": 140})),
    ])
    .await;
    let (r, on) = caption(&s, agent()).await;
    assert_eq!(r["captions"], 3, "{r}");
    assert!(r.get("note").is_none(), "{r}");
    assert_eq!(
        on,
        said(&[
            (315, 30, "One two"),
            (410, 30, "three four."),
            (470, 15, "Five")
        ])
    );
}

/// A clip whose sound was detached is two clips of one file: its words are captioned once, where they are heard.
#[tokio::test(flavor = "multi_thread")]
async fn a_picture_and_its_detached_sound_are_captioned_once() {
    let s = with_clips(&[
        (
            "video",
            json!({"start": 0, "in": 0, "out": 200, "audio": false, "link": "pair"}),
        ),
        (
            "audio",
            json!({"start": 30, "in": 0, "out": 200, "link": "pair"}),
        ),
    ])
    .await;
    let (r, on) = caption(&s, agent()).await;
    assert_eq!(r["captions"], 2, "{r}");
    assert_eq!(
        on,
        said(&[(45, 75, "One two three four."), (150, 30, "Five six.")])
    );
}

/// The captions land on the sequence asked for, and only on the clips asked for.
#[tokio::test(flavor = "multi_thread")]
async fn captions_go_on_the_sequence_and_the_clips_asked_for() {
    let s = with_clips(&[("video", json!({"start": 0, "in": 0, "out": 200}))]).await;
    let clip = |id: &str, start: i64| {
        json!({"id": id, "type": "clip", "version": 1, "asset": "av", "start": start, "in": 0, "out": 200, "volumeDb": 0,
            "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}})
    };
    let other = json!({"id": "other", "name": "Other", "markers": [], "comments": [], "tracks": [
        {"id": "ov", "kind": "video", "name": "V1", "muted": false, "items": [clip("one", 0), clip("two", 300)]},
        {"id": "ok", "kind": "caption", "name": "C1", "muted": false, "items": []},
    ]});
    let ops = json!({"actor": human(), "ops": [{"op": "addSequence", "sequence": other}]});
    let r = s.core.post("/api/ops", ops).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let ask = |more: Value| {
        let mut b = json!({"model": "whisper-test", "inputs": {"audio": "av", "language": "en"}, "actor": human()});
        b.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        s.core.post("/api/generate", b)
    };
    for (bad, why) in [
        (json!({"sequence": "gone"}), "no sequence gone"),
        (
            json!({"sequence": "other", "clips": ["clip0"]}),
            "no clip clip0",
        ),
        (json!({"clips": "one"}), "a list of item ids"),
        (
            json!({"sequence": "other", "wordsOf": "tk0"}),
            "no caption track tk0",
        ),
    ] {
        let r = ask(bad).await;
        assert_eq!(r.status, 400, "{}", r.text());
        assert!(r.text().contains(why), "{}", r.text());
    }
    let r = ask(json!({"sequence": "other", "clips": ["two"]})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["result"]["captions"], 2, "{done}");
    let on = |seq: Value| -> Vec<i64> {
        let tracks = seq["tracks"].as_array().unwrap().clone();
        let lines = tracks.into_iter().filter(|t| t["kind"] == "caption");
        lines
            .flat_map(|t| t["items"].as_array().unwrap().clone())
            .map(|i| i["start"].as_i64().unwrap())
            .collect()
    };
    let there = s.core.api("GET", "/api/sequence/other", None).await.json();
    assert_eq!(on(there), [315, 420]);
    // Clips say where they are. Without them the captions go on the timeline that was open when they were asked for.
    let r = ask(json!({"clips": ["one"]})).await;
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["result"]["captions"], 2, "{done}");
    let open = |id: &str| {
        s.core
            .post("/api/timelines", json!({"do": "open", "timeline": id}))
    };
    assert_eq!(open("other").await.status, 200);
    let r = ask(json!({})).await;
    assert_eq!(open(&s.seq).await.status, 200);
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["result"]["captions"], 4, "{done}");
    let there = s.core.api("GET", "/api/sequence/other", None).await.json();
    let mut starts = on(there);
    starts.sort();
    // Made again for the same clips, they took the place of the first ones.
    assert_eq!(starts, [15, 120, 315, 420]);
    let path = format!("/api/sequence/{}", s.seq);
    assert!(on(s.core.api("GET", &path, None).await.json()).is_empty());
}

/// When no clip of the file plays a word of it (all backwards, or cut before anyone speaks), nothing is put anywhere:
/// the answer is what the file says, and why.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_whose_clips_play_no_words_answers_with_the_lines() {
    let backwards =
        json!({"start": 0, "in": 0, "out": 200, "speed": -1, "speedFrom": 200, "duration": 200});
    for (clip, why) in [
        (backwards, "backwards"),
        (json!({"start": 0, "in": 0, "out": 10}), "none of its words"),
    ] {
        let s = with_clips(&[("video", clip)]).await;
        let (r, on) = caption(&s, agent()).await;
        assert_eq!((&r["captions"], on.len()), (&json!(0), 0), "{r}");
        assert_eq!(r["lines"].as_array().unwrap().len(), 2, "{r}");
        assert!(r["note"].as_str().unwrap().contains(why), "{r}");
    }
    // One of two: the other's words are captioned, and the answer says what was left out.
    let s = with_clips(&[
        (
            "video",
            json!({"start": 0, "in": 0, "out": 200, "speed": -1, "speedFrom": 200, "duration": 200}),
        ),
        ("video", json!({"start": 300, "in": 100, "out": 200})),
    ])
    .await;
    let (r, on) = caption(&s, agent()).await;
    assert_eq!(on, said(&[(320, 30, "Five six.")]));
    assert!(r["note"].as_str().unwrap().contains("backwards"), "{r}");
}

/// The work of a generation is not lost to a locked caption track: its captions get a track of their own.
#[tokio::test(flavor = "multi_thread")]
async fn captions_go_past_a_locked_caption_track() {
    let s = setup().await;
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    job_done(&s.core, job["id"].as_str().unwrap()).await;
    place_av(&s, 0, 0).await;
    let ops = json!([
        {"op": "addTrack", "sequence": s.seq, "kind": "caption", "name": "Mine", "id": "tLocked"},
        {"op": "setTrack", "sequence": s.seq, "track": "tLocked", "patch": {"locked": true}},
    ]);
    let path = format!("/api/sequence/{}", s.seq);
    let before = s.core.api("GET", &path, None).await.json();
    let mut lock: Vec<Value> = ops.as_array().unwrap().clone();
    for t in before["tracks"].as_array().unwrap() {
        if t["kind"] == "caption" {
            lock.push(json!({"op": "setTrack", "sequence": s.seq, "track": t["id"], "patch": {"locked": true}}));
        }
    }
    let r = s
        .core
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": lock})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = s
        .core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "whisper-test", "inputs": {"audio": "av"}, "actor": agent()})),
        )
        .await;
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    let seq = s.core.api("GET", &path, None).await.json();
    let on = seq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == done["result"]["track"])
        .unwrap();
    assert!(on.get("locked").is_none());
    assert_eq!(on["items"].as_array().unwrap().len(), 2);
}

/// Captions an agent generates inside a run are part of that run: undoing it takes them back.
#[tokio::test(flavor = "multi_thread")]
async fn generate_lands_in_the_run() {
    let s = setup().await;
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    job_done(&s.core, job["id"].as_str().unwrap()).await;
    place_av(&s, 0, 0).await;
    let run = s
        .core
        .api(
            "POST",
            "/api/runs",
            Some(json!({"actor": agent(), "description": "captions"})),
        )
        .await
        .json();
    let run_id = run["id"].as_str().unwrap().to_string();
    let r = s
        .core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "whisper-test", "inputs": {"audio": "av"}, "actor": agent(), "runId": run_id})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["result"]["captions"], 2, "{done}");
    let u = s
        .core
        .api(
            "POST",
            "/api/undo",
            Some(json!({"runId": run_id, "actor": agent()})),
        )
        .await;
    assert_eq!(u.status, 200, "{}", u.text());
    let seq = s
        .core
        .api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await
        .json();
    let captions = seq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["kind"] == "caption")
        .flat_map(|t| t["items"].as_array().unwrap().clone())
        .count();
    assert_eq!(captions, 0, "{seq}");
}

#[tokio::test(flavor = "multi_thread")]
async fn installs_in_one_job_then_generates_captions_lined_up_on_the_timeline() {
    let s = setup().await;
    // Not installed yet: generate says so, with the size.
    let r = s
        .core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "whisper-test", "inputs": {"audio": "av"}})),
        )
        .await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("NotInstalled")),
        "{}",
        r.text()
    );

    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    let done = job_done(&s.core, job["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    let calls = s.engine.calls.lock().unwrap().clone();
    let said: Vec<String> = calls
        .iter()
        .map(|(_, a, _)| a.iter().take(2).cloned().collect::<Vec<_>>().join(" "))
        .collect();
    assert!(said.contains(&"venv --python".to_string()), "{said:?}");
    // PyTorch from the CUDA 12.8 index, then the recipe's packages, then the files through the engine.
    let torch = calls
        .iter()
        .find(|(_, a, _)| a.contains(&"torch".to_string()))
        .unwrap();
    assert!(
        torch
            .1
            .contains(&ovs_core::models::install::TORCH_INDEX_CUDA.to_string())
    );
    // torchvision from the same index (image processors such as SAM 2's need it).
    assert!(
        torch.1.contains(&"torchvision".to_string()),
        "{:?}",
        torch.1
    );
    assert!(
        calls
            .iter()
            .any(|(_, a, _)| a.contains(&"transformers==4.0".to_string()))
    );
    let fetch = calls
        .iter()
        .find(|(_, a, _)| a.contains(&"fetch".to_string()))
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&fetch.2).unwrap()["files"][0]["repo"],
        "openai/whisper-large-v3-turbo"
    );
    let listed = s.core.api("GET", "/api/models", None).await.json();
    assert_eq!(listed["models"][0]["installed"], true);

    // Generate: the engine gets the asset's file path, the captions land on a caption track under the clip.
    place_av(&s, 60, 15).await;
    let r = s
        .core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "whisper-test", "inputs": {"audio": "av"}, "actor": agent()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["result"]["captions"], 2);
    // Captions are no files: the job leaves no empty folder.
    let out = s
        .core
        .tmp
        .path()
        .join("proj")
        .join("generated")
        .join(done["id"].as_str().unwrap());
    assert!(!out.exists(), "{}", out.display());
    let generated = s
        .engine
        .calls
        .lock()
        .unwrap()
        .iter()
        .find(|(_, a, _)| a.contains(&"generate".to_string()))
        .cloned()
        .unwrap();
    let sent: Value = serde_json::from_str(&generated.2).unwrap();
    assert_eq!(sent["inputs"]["audio"]["asset"], "av");
    assert!(
        sent["inputs"]["audio"]["path"]
            .as_str()
            .unwrap()
            .replace('\\', "/")
            .ends_with("media/a.mp4")
    );
    assert_eq!(sent["inputs"]["language"], "auto");
    let seq = s
        .core
        .api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await
        .json();
    let caps: Vec<(i64, i64, String)> = seq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["kind"] == "caption")
        .flat_map(|t| t["items"].as_array().unwrap().clone())
        .map(|i| {
            (
                i["start"].as_i64().unwrap(),
                i["duration"].as_i64().unwrap(),
                i["text"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        caps,
        // The clip plays from the file's frame 15: the first line starts with it, not before it.
        vec![(60, 30, "Hello there.".into()), (135, 30, "Bye.".into())]
    );
    let h = s
        .core
        .api("GET", "/api/history?summary=1", None)
        .await
        .json();
    let last = h["entries"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        (last["actor"]["name"].as_str(), last["description"].as_str()),
        (Some("claude"), Some("Captions from Whisper test"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_inputs_the_form_does_not_allow_and_removes_an_install() {
    let s = setup().await;
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    job_done(&s.core, job["id"].as_str().unwrap()).await;
    for (inputs, says) in [
        (json!({}), "needs audio"),
        (json!({"audio": "nope"}), "not an asset"),
        (
            json!({"audio": "av", "language": "fr"}),
            "one of auto, en, ko",
        ),
    ] {
        let r = s
            .core
            .api(
                "POST",
                "/api/generate",
                Some(json!({"model": "whisper-test", "inputs": inputs})),
            )
            .await;
        assert_eq!(r.status, 400, "{inputs}: {}", r.text());
        assert!(
            r.json()["error"]["message"]
                .as_str()
                .unwrap()
                .contains(says),
            "{}",
            r.text()
        );
    }
    assert_eq!(
        s.core
            .api(
                "POST",
                "/api/generate",
                Some(json!({"model": "nope", "inputs": {}}))
            )
            .await
            .status,
        404
    );
    assert_eq!(
        s.core
            .api("DELETE", "/api/models/whisper-test", None)
            .await
            .status,
        200
    );
    assert_eq!(
        s.core.api("GET", "/api/models", None).await.json()["models"][0]["installed"],
        false
    );
    assert_eq!(
        s.core
            .api("DELETE", "/api/models/whisper-test", None)
            .await
            .status,
        404
    );
}

/// What the card says is to be fetched starts from this number: it is what the files weigh at the entry's commit.
#[test]
fn shipped_recipes_say_what_their_files_weigh() {
    let all = ovs_core::models::recipe::load_recipes(&repo_root().join("recipes")).0;
    for (id, bytes) in [
        ("big-lama", 206_134_115.0),
        ("birefnet", 444_566_344.0),
        ("depth-anything-v2-small", 99_175_385.0),
        ("grounding-dino-tiny", 690_305_545.0),
        ("sam2-hiera-large", 897_904_604.0),
        ("vitpose", 515_857_047.0),
        ("whisper-turbo", 1_622_443_339.0),
    ] {
        let said = all.iter().find(|r| r.id == id).unwrap().disk_gb;
        assert!((said - bytes / 1e9).abs() < 0.1, "{id} says {said} GB");
    }
}

/// What the models OVS ships need on a Mac: each did its work on an M1 Pro with its GPU memory held to this much
/// (2026-12-24). Z-Image Turbo has not been run there.
#[test]
fn shipped_recipes_say_what_they_need_on_a_mac() {
    let mut said: Vec<_> = ovs_core::models::recipe::load_recipes(&repo_root().join("recipes"))
        .0
        .into_iter()
        .map(|r| (r.vram_on("mac"), r.platforms["mac"].clone(), r.id))
        .collect();
    said.sort_by(|a, b| a.2.cmp(&b.2));
    let said: Vec<_> = said
        .iter()
        .map(|(gb, runs, id)| (id.as_str(), *gb, runs.as_str()))
        .collect();
    let turbo = said.iter().find(|r| r.0 == "z-image-turbo").unwrap();
    assert_eq!(turbo.2, "untested");
    assert_eq!(
        said[..said.len() - 1],
        [
            ("big-lama", 6.0, "works"),
            ("birefnet", 6.0, "works"),
            ("depth-anything-v2-small", 2.0, "works"),
            ("dwpose", 1.0, "works"),
            ("grounding-dino-tiny", 3.0, "works"),
            ("sam2-hiera-large", 6.0, "works"),
            ("vitpose", 2.0, "works"),
            ("whisper-turbo", 7.0, "works"),
        ]
    );
}

/// BiRefNet on a Mac needs more than its 4 GB (measured 2026-12-24: half precision ran in 6 GB, not in 5): the card, its
/// reasons, the list agents read and `fit` all say so, and a Mac with 8 GB is told that it does not fit.
#[tokio::test]
async fn birefnet_says_what_it_needs_on_this_pc() {
    let root = Tmp::new("ovs-recipes-");
    let s = setup_in(root, repo_root().join("recipes"), Arc::new(FakeHub(vec![]))).await;
    let said = async |sys: ovs_core::models::sysinfo::SystemInfo| {
        s.models.play_for_tests(ovs_core::models::sysinfo::Place {
            os: if sys.os == "macos" {
                "macos"
            } else {
                crate::common::nvidia_pc().os
            },
            ..crate::common::nvidia_pc()
        });
        s.models.set_system_for_tests(Some(sys));
        let r = s
            .core
            .api(
                "GET",
                "/api/models/store?source=verified&noHf=1&q=birefnet",
                None,
            )
            .await
            .json();
        let card = r["cards"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == "birefnet")
            .unwrap()
            .clone();
        let l = s.core.api("GET", "/api/models", None).await.json();
        let row = l["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == "birefnet")
            .unwrap()
            .clone();
        assert_eq!(row["vramGbOn"], Value::Null, "one figure: {row}");
        (
            card["vramGb"].as_f64(),
            card["verdict"]["reasons"]["gpu"]["needGb"].as_f64(),
            row["vramGb"].as_f64(),
            card["verdict"]["status"].as_str().unwrap().to_string(),
        )
    };
    let mac = |ram: f64| ovs_core::models::sysinfo::SystemInfo {
        os: "macos".into(),
        gpu: ovs_core::models::gpu::Gpu::apple("Apple M1", ram).unwrap(),
        ram_gb: ram,
        free_disk_gb: 500.0,
    };
    let (six, four) = (Some(6.0), Some(4.0));
    assert_eq!(said(mac(32.0)).await, (six, six, six, "installable".into()));
    assert_eq!(said(mac(8.0)).await, (six, six, six, "tooBig".into()));
    assert_eq!(
        said(system(24.0, 64.0, 500.0)).await,
        (four, four, four, "installable".into())
    );
}

/// The recipes OVS ships all read (one generator, Z-Image Turbo; Wan 2.1 left: spec 2026-12-19-retire-wan-design.md
/// in ovs-dev), each has its family, adapter or runner, and every one is free for commercial use except DWPose (its
/// training data is non-commercial, and its recipe says so).
#[test]
fn shipped_recipes_load() {
    let (list, errors) = ovs_core::models::recipe::load_recipes(&repo_root().join("recipes"));
    assert!(errors.is_empty(), "{errors:?}");
    let ids: Vec<&str> = list.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "big-lama",
            "birefnet",
            "depth-anything-v2-small",
            "dwpose",
            "grounding-dino-tiny",
            "sam2-hiera-large",
            "vitpose",
            "whisper-turbo",
            "z-image-turbo"
        ]
    );
    // What a recipe downloads is what was looked at: every repository at a commit, and the one it loads too.
    let pinned = |r: Option<&String>| r.is_some_and(|r| ovs_core::models::recipe::is_commit(r));
    for r in &list {
        for f in &r.files {
            assert!(
                pinned(f.revision.as_ref()),
                "{}: {} has no commit",
                r.id,
                f.repo
            );
        }
        assert!(
            r.repo.is_none() || pinned(r.revision.as_ref()),
            "{}: no commit",
            r.id
        );
    }
    // A recipe that names a family names one that ships; z-image-turbo's has one decoder.
    let (families, problems) =
        ovs_core::models::family::load_families(&repo_root().join("families"));
    assert!(problems.is_empty(), "{problems:?}");
    for r in &list {
        if let Some(id) = &r.family {
            assert!(families.contains_key(id), "{}: family {id}", r.id);
        }
    }
    let z = list.iter().find(|r| r.id == "z-image-turbo").unwrap();
    let fam = &families[z.family.as_deref().expect("z-image-turbo has a family")];
    let decoders = fam
        .parts
        .values()
        .filter(|p| p.role == ovs_core::models::family::Role::Decoder)
        .count();
    assert_eq!(decoders, 1);
    for r in &list {
        // Each says how to use and prompt it, from its official documentation, with the link.
        let guide = r.guide.as_deref().unwrap_or_default();
        assert!(
            guide.len() > 80 && guide.contains("https://"),
            "{}: {guide:?}",
            r.id
        );
        // Its family's code (run by the engine), its own adapter, or a generic runner OVS ships.
        match &r.family {
            Some(id) => {
                assert!(
                    repo_root()
                        .join("families")
                        .join(id)
                        .join("family.py")
                        .is_file(),
                    "{}: family {id} has no family.py",
                    r.id
                );
                assert!(
                    !r.dir.join("adapter.py").exists(),
                    "{}: a family recipe runs in the engine, not an adapter",
                    r.id
                );
            }
            None => assert!(
                r.dir.join("adapter.py").is_file()
                    || r.runner
                        .as_deref()
                        .is_some_and(|x| ovs_core::models::runners::by_id(x).is_some()),
                "{}",
                r.id
            ),
        }
        if r.id == "dwpose" {
            assert!(!r.commercial && r.license_name.is_some(), "{}", r.id);
        } else {
            assert!(r.commercial, "{}", r.id);
        }
        assert!(r.reviewed, "{}", r.id);
        assert!(!r.files.is_empty() && r.python.torch, "{}", r.id);
        // What it does, in Korean too, for the Korean UI.
        let ko = r.summary_ko.as_deref().unwrap_or_default();
        assert!(
            ko.chars().any(|c| ('가'..='힣').contains(&c)),
            "{}: {ko:?}",
            r.id
        );
    }
}

/// VFX spec: the four VFX models ship verified, pinned to a commit, with the capabilities the VFX actions look for.
#[test]
fn vfx_recipes_ship_and_load() {
    let (list, _) = ovs_core::models::recipe::load_recipes(&repo_root().join("recipes"));
    let get = |id: &str| {
        list.iter()
            .find(|r| r.id == id)
            .unwrap_or_else(|| panic!("{id}"))
    };
    for (id, runner, cap, licence, code) in [
        (
            "sam2-hiera-large",
            "sam-mask",
            "segment",
            "Apache-2.0",
            false,
        ),
        ("birefnet", "matte", "remove-background", "MIT", false),
        (
            "grounding-dino-tiny",
            "detect",
            "detect",
            "Apache-2.0",
            false,
        ),
        ("big-lama", "inpaint", "inpaint", "Apache-2.0", false),
    ] {
        let r = get(id);
        assert_eq!(
            (r.runner.as_deref(), r.license.as_str(), r.remote_code),
            (Some(runner), licence, code),
            "{id}"
        );
        assert!(r.capabilities.iter().any(|c| c == cap), "{id}");
        assert!(r.commercial && r.reviewed, "{id}");
        let rev = r.files[0].revision.as_deref().unwrap_or("");
        assert!(ovs_core::models::recipe::is_commit(rev), "{id}: {rev}");
        assert_eq!(r.revision.as_deref(), Some(rev), "{id}");
    }
}

/// Speech longer than whisper's 30 s window: lines out of order or starting together failed the whole job
/// ("overlaps"). All of them land.
#[tokio::test(flavor = "multi_thread")]
async fn captions_out_of_order_or_starting_together_all_land() {
    let s = setup().await;
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    job_done(&s.core, job["id"].as_str().unwrap()).await;
    let r = s
        .core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "whisper-test", "inputs": {"audio": "av", "language": "ko"}})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["result"]["captions"], 3, "{done}");
}

/// Live check (2026-12-07): captions for a clip whose time already had captions failed ("overlaps"). They go on
/// the first caption track where they all fit, else on a new one.
#[tokio::test(flavor = "multi_thread")]
async fn captions_that_would_overlap_go_on_a_new_caption_track() {
    let s = setup().await;
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    job_done(&s.core, job["id"].as_str().unwrap()).await;
    let seq = s
        .core
        .api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await
        .json();
    let cc = seq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "caption")
        .map(|t| t["id"].as_str().unwrap().to_string());
    let mut ops = vec![];
    let cc = match cc {
        Some(t) => t,
        None => {
            ops.push(json!({"op": "addTrack", "sequence": s.seq, "kind": "caption", "name": "CC", "id": "tcc"}));
            "tcc".to_string()
        }
    };
    ops.push(json!({"op": "addItem", "sequence": s.seq, "track": cc, "item": {"type": "caption", "start": 0, "duration": 60, "text": "Old", "style": "default"}}));
    assert_eq!(
        s.core
            .api(
                "POST",
                "/api/ops",
                Some(json!({"actor": human(), "ops": ops}))
            )
            .await
            .status,
        200
    );

    let r = s
        .core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "whisper-test", "inputs": {"audio": "av"}})),
        )
        .await;
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_ne!(done["result"]["track"], json!(cc));
    let seq = s
        .core
        .api("GET", &format!("/api/sequence/{}", s.seq), None)
        .await
        .json();
    let caption_tracks: Vec<usize> = seq["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["kind"] == "caption")
        .map(|t| t["items"].as_array().unwrap().len())
        .collect();
    assert_eq!(caption_tracks, vec![1, 2]);
}

// --- model store (Open-VFX-Studio-dev specs/2026-12-07-model-store-design.md) ------------------------------------

pub(crate) fn system(vram: f64, ram: f64, disk: f64) -> ovs_core::models::sysinfo::SystemInfo {
    ovs_core::models::sysinfo::SystemInfo {
        os: crate::common::nvidia_pc().os.to_string(),
        gpu: ovs_core::models::gpu::Gpu {
            vendor: "nvidia".into(),
            name: "Test GPU".into(),
            vram_gb: vram,
        },
        ram_gb: ram,
        free_disk_gb: disk,
    }
}

fn hf_repo(
    id: &str,
    tag: &str,
    lib: &str,
    gated: Value,
    license: &str,
    files: &[(&str, u64)],
) -> Value {
    json!({"id": id, "sha": sha_of(id), "pipeline_tag": tag, "library_name": lib, "gated": gated, "downloads": 1000,
        "cardData": {"license": license},
        "siblings": files.iter().map(|(f, s)| json!({"rfilename": f, "size": s})).collect::<Vec<_>>()})
}

fn hf_repo_with(id: &str, base_model: &[&str], tags: &[&str], files: &[(&str, u64)]) -> Value {
    json!({"id": id, "sha": sha_of(id), "downloads": 1000, "tags": tags,
        "cardData": {"base_model": base_model},
        "siblings": files.iter().map(|(f, s)| json!({"rfilename": f, "size": s})).collect::<Vec<_>>()})
}

#[tokio::test]
async fn hub_helpers_read_a_repos_metadata_and_model_index() {
    let id = "org/base";
    let sha = sha_of(id);
    // Longer keys first: FakeHub takes the first key that is a substring of the URL.
    let key: &'static str = Box::leak(format!("resolve/{sha}/model_index.json").into_boxed_str());
    let hub = Arc::new(FakeHub(vec![
        (key, Some(json!({"_class_name": "FluxPipeline"}))),
        (
            "api/models/org/base",
            Some(hf_repo_with(
                id,
                &["org/root"],
                &["diffusers"],
                &[("model_index.json", 5)],
            )),
        ),
    ]));
    let r = ovs_core::models::hub::repo(hub.clone(), id).await.unwrap();
    assert_eq!(r.model.base_model, vec!["org/root".to_string()]);
    assert_eq!(r.model.tags, vec!["diffusers".to_string()]);
    let v = ovs_core::models::hub::file_json(hub, id, &r.sha, "model_index.json")
        .await
        .unwrap();
    assert_eq!(v["_class_name"], "FluxPipeline");
}

fn hub() -> FakeHub {
    let sam = hf_repo(
        "facebook/sam2.1-hiera-large",
        "mask-generation",
        "transformers",
        json!(false),
        "apache-2.0",
        &[
            ("config.json", 2000),
            ("model.safetensors", 900_000_000),
            ("sam2.1_hiera_large.pt", 900_000_000),
        ],
    );
    let bin_only = hf_repo(
        "old/sam-bin",
        "mask-generation",
        "transformers",
        json!(false),
        "apache-2.0",
        &[("config.json", 2000), ("pytorch_model.bin", 400_000_000)],
    );
    let gated = hf_repo(
        "facebook/sam3",
        "mask-generation",
        "transformers",
        json!("manual"),
        "other",
        &[("config.json", 2000), ("model.safetensors", 3_400_000_000)],
    );
    let birefnet = hf_repo(
        "ZhengPeng7/BiRefNet",
        "image-segmentation",
        "birefnet",
        json!(false),
        "mit",
        &[
            ("birefnet.py", 30000),
            ("BiRefNet_config.py", 500),
            ("config.json", 600),
            ("model.safetensors", 444_000_000),
        ],
    );
    let failing = hf_repo(
        "fail/model",
        "depth-estimation",
        "transformers",
        json!(false),
        "apache-2.0",
        &[("config.json", 600), ("model.safetensors", 100_000_000)],
    );
    let smoke_fails = hf_repo(
        "fail-smoke/depth",
        "depth-estimation",
        "transformers",
        json!(false),
        "apache-2.0",
        &[("config.json", 600), ("model.safetensors", 100_000_000)],
    );
    FakeHub(vec![
        ("api/models/fail-smoke/depth", Some(smoke_fails.clone())),
        (
            "api/models/slow-smoke/depth",
            Some(hf_repo(
                "slow-smoke/depth",
                "depth-estimation",
                "transformers",
                json!(false),
                "apache-2.0",
                &[("config.json", 600), ("model.safetensors", 100_000_000)],
            )),
        ),
        ("api/models/facebook/sam2.1-hiera-large", Some(sam.clone())),
        ("api/models/old/sam-bin", Some(bin_only.clone())),
        ("api/models/facebook/sam3", Some(gated.clone())),
        ("api/models/ZhengPeng7/BiRefNet", Some(birefnet.clone())),
        ("api/models/fail/model", Some(failing.clone())),
        ("search=sam", Some(json!([sam, bin_only, gated]))),
        ("search=background", Some(json!([]))),
        ("filter=background-removal", Some(json!([birefnet]))),
        ("search=whisper", None),
    ])
}

fn statuses(cards: &Value) -> Vec<(String, String)> {
    cards
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["id"].as_str().unwrap().to_string(),
                c["verdict"]["status"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// Before the first install the store counts the PyTorch environment in the disk a model needs.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_install_needs_disk_for_the_environment() {
    let s = setup().await;
    let big = s.recipes.path().join("big-test");
    std::fs::create_dir_all(&big).unwrap();
    std::fs::write(big.join("recipe.json"), json!({"id": "big-test", "name": "Big", "kind": "video", "license": "Apache-2.0", "commercial": true,
        "reviewed": true, "vramGb": 4, "diskGb": 30, "python": {"torch": true}, "inputs": [], "output": "video"}).to_string()).unwrap();
    s.models
        .set_system_for_tests(Some(system(24.0, 64.0, 300.0)));
    let disk = |r: &Value| {
        r["cards"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "big-test")
            .unwrap()["verdict"]["reasons"]["disk"]
            .clone()
    };
    let r = s
        .core
        .api("GET", "/api/models/store?source=verified", None)
        .await
        .json();
    assert_eq!(disk(&r)["needGb"], 33.5);
    assert_eq!(disk(&r)["envGb"], 3.5);
    // The card says what comes: its files and the packages as they weigh, not the room they take.
    let download = |r: &Value| {
        let c = (r["cards"].as_array().unwrap().iter())
            .find(|c| c["id"] == "big-test")
            .unwrap();
        c["download"].clone()
    };
    let first = download(&r);
    let packages = first["packagesGb"].as_f64().unwrap();
    assert!(packages > 0.1, "{first}");
    assert!(
        (first["gb"].as_f64().unwrap() - 30.0 - packages).abs() < 0.01,
        "{first}"
    );
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    job_done(&s.core, job["id"].as_str().unwrap()).await;
    let r = s
        .core
        .api("GET", "/api/models/store?source=verified", None)
        .await
        .json();
    assert_eq!(disk(&r)["needGb"], 30.0);
    assert_eq!(disk(&r)["envGb"], 0.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn store_lists_installed_and_verified_with_verdicts() {
    let s = setup().await;
    let big = s.recipes.path().join("big-test");
    std::fs::create_dir_all(&big).unwrap();
    std::fs::write(big.join("recipe.json"), json!({"id": "big-test", "name": "Big", "summary": "A big video model.", "summaryKo": "큰 영상 모델이에요.", "kind": "video", "license": "Apache-2.0", "commercial": true,
        "reviewed": true, "vramGb": 40, "diskGb": 30, "python": {"torch": true}, "inputs": [], "output": "video"}).to_string()).unwrap();
    s.models
        .set_system_for_tests(Some(system(24.0, 64.0, 300.0)));
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    job_done(&s.core, job["id"].as_str().unwrap()).await;
    let r = s
        .core
        .api("GET", "/api/models/store?source=verified", None)
        .await
        .json();
    assert_eq!(r["system"]["gpu"]["vramGb"], 24.0);
    // A card says what the model does in Korean too, when its recipe does.
    let big_card = r["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "big-test")
        .unwrap();
    assert_eq!(big_card["summaryKo"], "큰 영상 모델이에요.");
    let mut got = statuses(&r["cards"]);
    got.sort();
    assert_eq!(
        got,
        vec![
            ("big-test".into(), "slow".into()),
            ("whisper-test".into(), "ready".into())
        ]
    );
    assert_eq!(r["cards"][0]["source"], "verified");
    s.models
        .set_system_for_tests(Some(system(24.0, 16.0, 300.0)));
    let r = s
        .core
        .api("GET", "/api/models/store?source=verified", None)
        .await
        .json();
    let big = r["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "big-test")
        .unwrap()
        .clone();
    assert_eq!(big["verdict"]["status"], "tooBig");
    assert_eq!(big["verdict"]["reasons"]["gpu"]["needGb"], 40.0);
    let installed = s
        .core
        .api("GET", "/api/models/store?source=installed", None)
        .await
        .json();
    assert_eq!(
        statuses(&installed["cards"]),
        vec![("whisper-test".to_string(), "ready".to_string())]
    );
    let runs = s
        .core
        .api("GET", "/api/models/store?source=verified&runsHere=1", None)
        .await
        .json();
    assert_eq!(
        statuses(&runs["cards"]),
        vec![("whisper-test".to_string(), "ready".to_string())]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn store_hf_search_with_verdicts() {
    let s = setup_with(Arc::new(hub())).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let r = s
        .core
        .api("GET", "/api/models/store?source=hf&q=sam", None)
        .await
        .json();
    assert_eq!(
        statuses(&r["cards"]),
        vec![
            (
                "hf--facebook--sam2.1-hiera-large".to_string(),
                "installable".to_string()
            ),
            (
                "hf--old--sam-bin".to_string(),
                "unsupportedModel".to_string()
            ),
            ("hf--facebook--sam3".to_string(), "needsAccount".to_string()),
        ]
    );
    let sam = &r["cards"][0];
    assert_eq!(
        (
            sam["source"].as_str(),
            sam["runner"].as_str(),
            sam["repo"].as_str()
        ),
        (
            Some("huggingface"),
            Some("sam-mask"),
            Some("facebook/sam2.1-hiera-large")
        )
    );
    // Only the files the runner keeps count: not the .pt copy.
    assert_eq!(sam["sizeGb"], 0.9);
    assert_eq!(sam["commercial"], true);
    assert_eq!(sam["verdict"]["reasons"]["verified"], false);

    // A PC with no GPU OVS can use: a model of a runner that runs on the CPU (masks here) can be installed, slower,
    // and says this model was not tried on the CPU.
    s.models
        .set_system_for_tests(Some(ovs_core::models::sysinfo::SystemInfo {
            gpu: ovs_core::models::gpu::Gpu::none(),
            ..system(0.0, 32.0, 300.0)
        }));
    let r = s
        .core
        .api("GET", "/api/models/store?source=hf&q=sam", None)
        .await
        .json();
    let sam = &r["cards"][0];
    assert_eq!(sam["id"], "hf--facebook--sam2.1-hiera-large");
    assert_eq!(sam["verdict"]["status"], "slow", "{sam}");
    assert_eq!(sam["verdict"]["reasons"]["gpu"]["fit"], "cpu");
    assert_eq!(sam["verdict"]["reasons"]["platformStatus"], "untested");
}

/// Hugging Face models get a CPU entry only for runners that run on the CPU: never image generation.
#[test]
fn only_runners_that_run_on_the_cpu_get_a_cpu_entry() {
    use ovs_core::models::{runners, store};
    for r in runners::RUNNERS {
        let p = store::platforms_of_runner(Some(r));
        let cpu = p.get("windows-none").map(String::as_str);
        if r.kind == "image" || r.kind == "video" {
            assert_eq!(cpu, None, "{}", r.id);
        } else {
            assert_eq!(cpu, Some("untested"), "{}", r.id);
        }
        assert_eq!(p.get("windows-nvidia").map(String::as_str), Some("works"));
    }
    assert_eq!(store::platforms_of_runner(None).get("windows-none"), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn hf_unavailable_message() {
    let s = setup_with(Arc::new(hub())).await;
    let r = s
        .core
        .api("GET", "/api/models/store?q=whisper", None)
        .await
        .json();
    assert!(
        r["hfError"].as_str().unwrap().contains("Hugging Face"),
        "{r}"
    );
    // The verified models are still there.
    assert!(
        r["cards"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == "whisper-test")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_model_installs_at_once_when_the_user_lets_agents_install() {
    let s = setup_with(Arc::new(hub())).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let_agents_install(&s.core).await;
    let body = json!({"repo": "ZhengPeng7/BiRefNet", "actor": agent()});
    let r = s
        .core
        .api("POST", "/api/models/hf/install", Some(body))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
}

#[tokio::test(flavor = "multi_thread")]
async fn code_model_needs_the_users_allowance() {
    let s = setup_with(Arc::new(hub())).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let card = s
        .core
        .api("GET", "/api/models/store?source=hf&q=sam", None)
        .await; // warms nothing; BiRefNet below
    assert_eq!(card.status, 200);
    let ask = |body: Value| s.core.api("POST", "/api/models/hf/install", Some(body));
    let r = ask(json!({"repo": "ZhengPeng7/BiRefNet", "actor": human()})).await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("NeedsCodeAllowance")),
        "{}",
        r.text()
    );
    // An agent cannot allow code itself: its request goes to the user, who sees that the model runs code.
    let r = ask(json!({"repo": "ZhengPeng7/BiRefNet", "allowCode": true, "actor": agent()})).await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("NeedsApproval")),
        "{}",
        r.text()
    );
    // What the agent reads is one clean sentence (no run of spaces from a broken line continuation).
    let msg = r.json()["error"]["message"].as_str().unwrap().to_string();
    assert!(!msg.contains("  "), "{msg}");
    let r = ask(json!({"repo": "ZhengPeng7/BiRefNet", "allowCode": true, "actor": human()})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    let recipe: Value = serde_json::from_str(
        &std::fs::read_to_string(
            s.models
                .paths
                .models()
                .join("recipes")
                .join("hf--zhengpeng7--birefnet")
                .join("recipe.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        (
            recipe["runner"].as_str(),
            recipe["remoteCode"].as_bool(),
            recipe["revision"].as_str()
        ),
        (
            Some("matte"),
            Some(true),
            Some(sha_of("ZhengPeng7/BiRefNet").as_str())
        )
    );
    assert_eq!(
        recipe["files"][0]["revision"],
        sha_of("ZhengPeng7/BiRefNet")
    );
    let installed = s
        .core
        .api("GET", "/api/models/store?source=installed", None)
        .await
        .json();
    assert_eq!(
        statuses(&installed["cards"]),
        vec![("hf--zhengpeng7--birefnet".to_string(), "ready".to_string())]
    );
    // A gated one is refused before anything downloads.
    let r = ask(json!({"repo": "facebook/sam3", "actor": human()})).await;
    assert_eq!(r.json()["error"]["code"], "NeedsAccount");
}

// --- gated models through the user's Hugging Face account (stage 2a) ------------------------------------------

/// The hub with a bearer read: the repository's metadata answers (as Hugging Face's does for a gated one) whether or
/// not the terms were accepted; only a file does not (403 until accepted, 401 for a revoked token, a redirect to the
/// CDN once accepted). It records the tokens it was asked with and the files probed.
struct Account {
    inner: FakeHub,
    terms_accepted: bool,
    revoked: bool,
    tokens: Mutex<Vec<String>>,
    probed: Mutex<Vec<String>>,
}
impl ovs_core::agent_install::Fetch for Account {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        self.inner.get(url)
    }
    fn get_bearer(&self, url: &str, token: &str) -> std::io::Result<Vec<u8>> {
        self.tokens.lock().unwrap().push(token.to_string());
        self.inner.get(url)
    }
    fn head_bearer(&self, url: &str, token: &str) -> std::io::Result<u16> {
        self.tokens.lock().unwrap().push(token.to_string());
        self.probed.lock().unwrap().push(url.to_string());
        Ok(if self.revoked {
            401
        } else if self.terms_accepted {
            302
        } else {
            403
        })
    }
}

fn connect(s: &Setup) {
    ovs_core::secrets::write_hf(
        &*s.secrets,
        &ovs_core::secrets::HfCredential::pasted("hf_test_token"),
    )
    .unwrap();
}

fn account_hub(terms_accepted: bool) -> Arc<Account> {
    Arc::new(Account {
        inner: hub(),
        terms_accepted,
        revoked: false,
        tokens: Mutex::new(Vec::new()),
        probed: Mutex::new(Vec::new()),
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_token_says_connect_again() {
    let hub = Arc::new(Account {
        inner: hub(),
        terms_accepted: true,
        revoked: true,
        tokens: Mutex::new(Vec::new()),
        probed: Mutex::new(Vec::new()),
    });
    let s = setup_with(hub).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    connect(&s);
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "facebook/sam3", "actor": human()})),
        )
        .await;
    let e = &r.json()["error"];
    assert_eq!((r.status, e["code"].as_str()), (409, Some("NeedsAccount")));
    assert_eq!(
        e["message"],
        "Your Hugging Face connection no longer works. Connect it again in Settings › Accounts."
    );
    assert_eq!(e["settings"], "accounts");
    // Connecting again is done in Settings: no page to open (the same as a failed download says).
    assert!(e.get("url").is_none(), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_that_cannot_read_gated_repos_says_so() {
    // Hugging Face refuses the file (403), and the stored token was found unable to read gated repositories: the
    // fix is a new token or a new sign-in, not the model's terms.
    let s = setup_with(account_hub(false)).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let mut c = ovs_core::secrets::HfCredential::pasted("hf_test_token");
    c.gated_read = Some(false);
    ovs_core::secrets::write_hf(&*s.secrets, &c).unwrap();
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "facebook/sam3", "actor": human()})),
        )
        .await;
    let e = &r.json()["error"];
    assert_eq!(
        (r.status, e["code"].as_str()),
        (409, Some("NoGatedAccess")),
        "{e}"
    );
    assert_eq!(
        e["message"],
        "Your Hugging Face token cannot download gated models. Sign in again, or create a token with 'Read access to public gated repositories'."
    );
    assert_eq!(e["settings"], "accounts");
    assert!(e.get("url").is_none(), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn gated_without_an_account_says_how_to_connect() {
    let s = setup_with(account_hub(true)).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "facebook/sam3", "actor": human()})),
        )
        .await;
    let e = &r.json()["error"];
    assert_eq!((r.status, e["code"].as_str()), (409, Some("NeedsAccount")));
    assert_eq!(
        e["message"],
        "facebook/sam3 needs your Hugging Face account. Connect it in Settings › Accounts, accept the model's terms on its page, then try again."
    );
    assert_eq!(e["url"], "https://huggingface.co/facebook/sam3");
    assert_eq!(e["settings"], "accounts");
}

#[tokio::test(flavor = "multi_thread")]
async fn gated_with_an_account_installs() {
    let hub = account_hub(true);
    let s = setup_with(hub.clone()).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    connect(&s);
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "facebook/sam3", "actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    // The repository was read with the user's token, and the fetch step ran.
    // The metadata read does not say whether the terms were accepted: one real file is probed (HEAD, no download).
    assert_eq!(
        *hub.probed.lock().unwrap(),
        vec![format!(
            "https://huggingface.co/facebook/sam3/resolve/{}/config.json",
            sha_of("facebook/sam3")
        )]
    );
    assert!(
        hub.tokens
            .lock()
            .unwrap()
            .iter()
            .all(|t| t == "hf_test_token")
    );
    assert!(
        s.engine
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|(_, a, _)| a.contains(&"fetch".to_string()))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn gated_terms_not_accepted_says_open_the_page() {
    let s = setup_with(account_hub(false)).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    connect(&s);
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "facebook/sam3", "actor": human()})),
        )
        .await;
    let e = &r.json()["error"];
    assert_eq!((r.status, e["code"].as_str()), (409, Some("AcceptTerms")));
    assert_eq!(
        e["message"],
        "Accept facebook/sam3's terms on its Hugging Face page with your account, then try again."
    );
    assert_eq!(e["url"], "https://huggingface.co/facebook/sam3");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_store_card_of_a_gated_model_is_installable_once_connected() {
    let s = setup_with(account_hub(true)).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let card = |r: &Value| {
        r["cards"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == "hf--facebook--sam3")
            .cloned()
            .unwrap()
    };
    let r = s
        .core
        .api("GET", "/api/models/store?source=hf&q=sam", None)
        .await
        .json();
    assert_eq!(card(&r)["verdict"]["status"], "needsAccount");
    connect(&s);
    let r = s
        .core
        .api("GET", "/api/models/store?source=hf&q=sam", None)
        .await
        .json();
    let c = card(&r);
    assert_eq!(c["verdict"]["status"], "installable", "{c}");
    // The gate stays on the card: the studio can say the model is gated.
    assert_eq!(c["verdict"]["reasons"]["gated"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_store_answers_while_a_renewal_holds_the_entry_lock() {
    // A renewal holds the Hugging Face entry lock across a token request (up to 15 s, on a blocking thread). Whether
    // an account is connected is read on async threads (the store, an install's checks), so it must not wait for it.
    let s = setup_with(account_hub(true)).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    add_recipe(
        &s,
        "marked",
        json!([{"repo": "facebook/sam3", "gated": true}]),
    );
    connect(&s);
    let urls = [
        "/api/models/store?source=hf&q=sam",
        "/api/models/store?source=verified",
    ];
    for url in urls {
        assert_eq!(s.core.api("GET", url, None).await.status, 200, "{url}");
    }
    let (held_tx, held) = std::sync::mpsc::channel();
    let (done, done_rx) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let _entry = ovs_core::secrets::hf_entry_lock();
        held_tx.send(()).unwrap();
        let _ = done_rx.recv_timeout(std::time::Duration::from_secs(6));
    });
    held.recv().unwrap();
    let started = std::time::Instant::now();
    let mut answers = Vec::new();
    for url in urls {
        answers.push(s.core.api("GET", url, None).await.json());
    }
    let took = started.elapsed();
    let _ = done.send(());
    holder.join().unwrap();
    assert!(
        took < std::time::Duration::from_secs(3),
        "the store waited for the entry lock: {took:?}"
    );
    let sam = answers[0]["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "hf--facebook--sam3")
        .cloned()
        .unwrap();
    assert_eq!(sam["verdict"]["status"], "installable", "{sam}");
}

/// The shipped Z-Image Turbo family with its transformer files marked as in a gated repository.
async fn gated_family_setup(fetch: Arc<dyn ovs_core::agent_install::Fetch>) -> Setup {
    let root = Tmp::new("ovs-gated-family-");
    let rd = root.path().join("recipes").join("z-image-turbo");
    let fd = root.path().join("families").join("z-image-turbo");
    std::fs::create_dir_all(&rd).unwrap();
    std::fs::create_dir_all(&fd).unwrap();
    std::fs::write(
        rd.join("recipe.json"),
        include_str!("../../../recipes/z-image-turbo/recipe.json"),
    )
    .unwrap();
    let mut fam: Value =
        serde_json::from_str(include_str!("../../../families/z-image-turbo/family.json")).unwrap();
    for v in fam["parts"]["transformer"]["variants"]
        .as_array_mut()
        .unwrap()
    {
        v["files"]["gated"] = json!(true);
    }
    std::fs::write(fd.join("family.json"), fam.to_string()).unwrap();
    let recipes_dir = root.path().join("recipes");
    setup_in(root, recipes_dir, fetch).await
}

fn family_hub() -> FakeHub {
    FakeHub(vec![(
        "api/models/Tongyi-MAI/Z-Image-Turbo",
        Some(hf_repo(
            "Tongyi-MAI/Z-Image-Turbo",
            "text-to-image",
            "diffusers",
            json!("auto"),
            "apache-2.0",
            &[
                ("model_index.json", 500),
                ("transformer/a.safetensors", 100),
            ],
        )),
    )])
}

#[tokio::test(flavor = "multi_thread")]
async fn a_family_in_a_gated_repo_installs_when_connected() {
    let hub = Arc::new(Account {
        inner: family_hub(),
        terms_accepted: true,
        revoked: false,
        tokens: Mutex::new(Vec::new()),
        probed: Mutex::new(Vec::new()),
    });
    let s = gated_family_setup(hub.clone()).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let ask = || {
        s.core
            .api("POST", "/api/models/z-image-turbo/install", None)
    };
    let r = ask().await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("NeedsAccount")),
        "{}",
        r.text()
    );
    assert_eq!(
        r.json()["error"]["url"],
        "https://huggingface.co/Tongyi-MAI/Z-Image-Turbo"
    );
    connect(&s);
    let r = ask().await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    assert!(
        hub.tokens
            .lock()
            .unwrap()
            .iter()
            .all(|t| t == "hf_test_token")
    );
    // The probe is a file the install takes (the transformer's), not just any.
    assert_eq!(
        *hub.probed.lock().unwrap(),
        vec![format!(
            "https://huggingface.co/Tongyi-MAI/Z-Image-Turbo/resolve/{}/transformer/a.safetensors",
            sha_of("Tongyi-MAI/Z-Image-Turbo")
        )]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_install_leaves_nothing() {
    let s = setup_with(Arc::new(hub())).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    // What a download leaves when it stops part-way: its partial files take disk space until removed.
    let partial = s
        .models
        .paths
        .models()
        .join("hf")
        .join("hub")
        .join("models--fail--model");
    std::fs::create_dir_all(partial.join("blobs")).unwrap();
    std::fs::write(
        partial.join("blobs").join("abc.incomplete"),
        vec![0u8; 1000],
    )
    .unwrap();
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "fail/model", "actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "failed");
    assert!(
        done["error"].as_str().unwrap().contains("disk full"),
        "{done}"
    );
    assert!(
        !s.models
            .paths
            .models()
            .join("recipes")
            .join("hf--fail--model")
            .exists()
    );
    assert!(!s.models.paths.marker("hf--fail--model").exists());
    assert!(!partial.exists(), "the partial download is removed");
}

// --- the signed online list -----------------------------------------------------------------------------------

/// Serves files from memory by URL suffix.
struct FakeSite(std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>);
impl ovs_core::agent_install::Fetch for FakeSite {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        let files = self.0.lock().unwrap();
        files
            .iter()
            .find(|(k, _)| url.ends_with(k.as_str()))
            .map(|(_, v)| v.clone())
            .ok_or_else(|| std::io::Error::other("404"))
    }
}

pub(crate) fn test_key() -> ed25519_dalek::SigningKey {
    ed25519_dalek::SigningKey::from_bytes(&[7u8; 32])
}

pub(crate) fn sha(b: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// A signed list with these recipes (each just a recipe.json), served at https://reg.test/.
fn publish(site: &FakeSite, ids: &[&str], tamper: bool) {
    publish_full(site, ids, tamper, "", "t");
}

/// Publishes the list with each recipe's name ending in `version` (a changed entry under the same id).
fn publish_version(site: &FakeSite, ids: &[&str], tamper: bool, version: &str) {
    publish_full(site, ids, tamper, version, "t");
}

/// Publishes the list made at `generated` (an ISO time, as `scripts/registry-sign.mjs` writes it).
fn publish_at(site: &FakeSite, ids: &[&str], generated: &str) {
    publish_full(site, ids, false, "", generated);
}

fn publish_full(site: &FakeSite, ids: &[&str], tamper: bool, version: &str, generated: &str) {
    use ed25519_dalek::Signer;
    let mut files = site.0.lock().unwrap();
    files.clear();
    let mut recipes = vec![];
    for id in ids {
        let body = json!({"id": id, "name": format!("{id}{version}"), "kind": "image", "license": "MIT", "commercial": true, "reviewed": true, "vramGb": 4, "diskGb": 1,
            "python": {"torch": true}, "inputs": [], "output": "image"}).to_string().into_bytes();
        let card: Value = serde_json::from_slice(&body).unwrap();
        recipes.push(json!({"id": id, "card": card, "files": [{"path": "recipe.json", "sha256": sha(&body)}]}));
        let served = if tamper {
            b"{\"id\":\"evil\"}".to_vec()
        } else {
            body
        };
        files.insert(format!("/{id}/recipe.json"), served);
    }
    let index =
        serde_json::to_vec(&json!({"version": 3, "generated": generated, "recipes": recipes}))
            .unwrap();
    let sig: String = test_key()
        .sign(&index)
        .to_bytes()
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect();
    files.insert("/index.json".into(), index);
    files.insert("/index.json.sig".into(), sig.into_bytes());
}

async fn registry_setup() -> (Setup, Arc<FakeSite>) {
    let site = Arc::new(FakeSite(std::sync::Mutex::new(Default::default())));
    let s = setup_with(site.clone()).await;
    s.models
        .use_registry_key(test_key().verifying_key().to_bytes());
    (s, site)
}

#[tokio::test(flavor = "multi_thread")]
async fn registry_accepts_a_signed_list() {
    let (s, site) = registry_setup().await;
    publish(&site, &["reg-a", "reg-b"], false);
    let n = ovs_core::models::registry::refresh_with_key(
        &s.models,
        "https://reg.test",
        &test_key().verifying_key().to_bytes(),
    )
    .await
    .unwrap();
    assert_eq!(n, 2);
    let ids: Vec<String> = s.models.recipes().iter().map(|r| r.id.clone()).collect();
    assert!(
        ids.contains(&"reg-a".to_string()) && ids.contains(&"whisper-test".to_string()),
        "{ids:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn registry_rejects_bad_signature() {
    let (s, site) = registry_setup().await;
    publish(&site, &["reg-a"], false);
    let wrong = ed25519_dalek::SigningKey::from_bytes(&[9u8; 32])
        .verifying_key()
        .to_bytes();
    let e = ovs_core::models::registry::refresh_with_key(&s.models, "https://reg.test", &wrong)
        .await
        .unwrap_err();
    assert!(e.contains("signature"), "{e}");
    assert!(!s.models.recipes().iter().any(|r| r.id == "reg-a"));
}

#[tokio::test(flavor = "multi_thread")]
async fn registry_rejects_a_changed_file() {
    let (s, site) = registry_setup().await;
    publish(&site, &["reg-a"], true);
    let key = test_key().verifying_key().to_bytes();
    ovs_core::models::registry::refresh_with_key(&s.models, "https://reg.test", &key)
        .await
        .unwrap();
    let job = s
        .core
        .api("POST", "/api/models/reg-a/install", None)
        .await
        .json();
    let done = job_done(&s.core, job["id"].as_str().unwrap()).await;
    assert!(
        done["error"].as_str().unwrap().contains("does not match"),
        "{done}"
    );
    assert!(!s.models.paths.registry_recipes().join("reg-a").exists());
}

/// A list older than the one already accepted (a replayed old list) is refused; the newer list stays.
#[tokio::test(flavor = "multi_thread")]
async fn registry_refuses_an_older_list() {
    let (s, site) = registry_setup().await;
    let key = test_key().verifying_key().to_bytes();
    publish_at(&site, &["reg-new"], "2026-12-05T00:00:00.000Z");
    ovs_core::models::registry::refresh_with_key(&s.models, "https://reg.test", &key)
        .await
        .unwrap();
    publish_at(&site, &["reg-old"], "2026-12-01T00:00:00.000Z");
    let e = ovs_core::models::registry::refresh_with_key(&s.models, "https://reg.test", &key)
        .await
        .unwrap_err();
    assert!(e.contains("older"), "{e}");
    let ids: Vec<String> = s.models.recipes().iter().map(|r| r.id.clone()).collect();
    assert!(ids.contains(&"reg-new".to_string()), "{ids:?}");
    assert!(!ids.contains(&"reg-old".to_string()), "{ids:?}");
    // The same list again is fine.
    publish_at(&site, &["reg-new"], "2026-12-05T00:00:00.000Z");
    ovs_core::models::registry::refresh_with_key(&s.models, "https://reg.test", &key)
        .await
        .unwrap();
}

/// Refreshes that overlap (the startup check and the store button) each finish with the list in place.
#[tokio::test(flavor = "multi_thread")]
async fn overlapping_refreshes_all_succeed() {
    let (s, site) = registry_setup().await;
    let key = test_key().verifying_key().to_bytes();
    publish(&site, &["reg-a", "reg-b", "reg-c"], false);
    let models = s.models.clone();
    let runs: Vec<_> = (0..8)
        .map(|_| {
            let m = models.clone();
            tokio::spawn(async move {
                ovs_core::models::registry::refresh_with_key(&m, "https://reg.test", &key).await
            })
        })
        .collect();
    for r in runs {
        assert_eq!(r.await.unwrap(), Ok(3));
    }
    assert!(s.models.recipes().iter().any(|r| r.id == "reg-c"));
}

#[tokio::test(flavor = "multi_thread")]
async fn installed_survives_registry_change() {
    let (s, site) = registry_setup().await;
    let key = test_key().verifying_key().to_bytes();
    publish(&site, &["reg-a"], false);
    ovs_core::models::registry::refresh_with_key(&s.models, "https://reg.test", &key)
        .await
        .unwrap();
    let job = s
        .core
        .api("POST", "/api/models/reg-a/install", None)
        .await
        .json();
    assert_eq!(
        job_done(&s.core, job["id"].as_str().unwrap()).await["state"],
        "done"
    );
    publish(&site, &["reg-b"], false);
    ovs_core::models::registry::refresh_with_key(&s.models, "https://reg.test", &key)
        .await
        .unwrap();
    let installed = s
        .core
        .api("GET", "/api/models/store?source=installed", None)
        .await
        .json();
    assert_eq!(
        statuses(&installed["cards"]),
        vec![("reg-a".to_string(), "ready".to_string())]
    );
    assert_eq!(
        s.core.api("DELETE", "/api/models/reg-a", None).await.status,
        200
    );
}

/// An unverified model is tried once right after it installs; when it does not run here the card says so.
#[tokio::test(flavor = "multi_thread")]
async fn hf_install_runs_the_smoke_test() {
    let s = setup_with(Arc::new(hub())).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    for (repo, id) in [
        (
            "facebook/sam2.1-hiera-large",
            "hf--facebook--sam2.1-hiera-large",
        ),
        ("fail-smoke/depth", "hf--fail-smoke--depth"),
    ] {
        let r = s
            .core
            .api(
                "POST",
                "/api/models/hf/install",
                Some(json!({"repo": repo, "actor": human()})),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
        assert_eq!(done["state"], "done", "{id}: {done}");
    }
    let calls = s.engine.calls.lock().unwrap().clone();
    let smoke = calls
        .iter()
        .find(|(_, a, i)| a.contains(&"smoke".to_string()) && i.contains("sam2.1"))
        .unwrap();
    let job: Value = serde_json::from_str(&smoke.2).unwrap();
    assert_eq!(
        (job["runner"].as_str(), job["revision"].as_str()),
        (
            Some("sam-mask"),
            Some(sha_of("facebook/sam2.1-hiera-large").as_str())
        )
    );
    let installed = s
        .core
        .api("GET", "/api/models/store?source=installed", None)
        .await
        .json();
    let by = |id: &str| {
        installed["cards"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap()
            .clone()
    };
    assert!(by("hf--facebook--sam2.1-hiera-large")["smokeError"].is_null());
    assert!(
        by("hf--fail-smoke--depth")["smokeError"]
            .as_str()
            .unwrap()
            .contains("no kernel image")
    );
}

// --- install rules for agents and the approval the user gives -------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn agent_cannot_install_unverified_without_approval() {
    let s = setup_with(Arc::new(hub())).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "facebook/sam2.1-hiera-large", "actor": agent()})),
        )
        .await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("NeedsApproval")),
        "{}",
        r.text()
    );
    assert!(
        r.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("asked the user"),
        "{}",
        r.text()
    );
    let list = s
        .core
        .api("GET", "/api/models/approvals", None)
        .await
        .json();
    let a = list["approvals"][0].clone();
    assert_eq!(
        (a["repo"].as_str(), a["client"].as_str(),),
        (Some("facebook/sam2.1-hiera-large"), Some("claude"))
    );
    // All that a yes fetches: the model's 0.9 GB and the engine's Python packages, none of which is here.
    assert!(a["sizeGb"].as_f64().unwrap() > 1.0, "{a}");
    // Asking twice does not stack requests.
    s.core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "facebook/sam2.1-hiera-large", "actor": agent()})),
        )
        .await;
    assert_eq!(
        s.core
            .api("GET", "/api/models/approvals", None)
            .await
            .json()["approvals"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let ok = s
        .core
        .api(
            "POST",
            &format!("/api/models/approvals/{}", a["id"].as_str().unwrap()),
            Some(json!({"approve": true})),
        )
        .await;
    assert_eq!(ok.status, 200, "{}", ok.text());
    assert_eq!(
        job_done(&s.core, ok.json()["id"].as_str().unwrap()).await["state"],
        "done"
    );
    assert!(
        s.core
            .api("GET", "/api/models/approvals", None)
            .await
            .json()["approvals"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(s.models.installed("hf--facebook--sam2.1-hiera-large"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_declined_approval_installs_nothing() {
    let s = setup_with(Arc::new(hub())).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    s.core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "facebook/sam2.1-hiera-large", "actor": agent()})),
        )
        .await;
    let id = s
        .core
        .api("GET", "/api/models/approvals", None)
        .await
        .json()["approvals"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let r = s
        .core
        .api(
            "POST",
            &format!("/api/models/approvals/{id}"),
            Some(json!({"approve": false})),
        )
        .await;
    assert_eq!(
        (r.status, r.json()["declined"].as_bool()),
        (200, Some(true))
    );
    assert!(
        s.core
            .api("GET", "/api/models/approvals", None)
            .await
            .json()["approvals"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(!s.models.installed("hf--facebook--sam2.1-hiera-large"));
}

#[tokio::test(flavor = "multi_thread")]
async fn install_follows_the_verdict() {
    let s = setup().await;
    let big = s.recipes.path().join("big-test");
    std::fs::create_dir_all(&big).unwrap();
    std::fs::write(big.join("recipe.json"), json!({"id": "big-test", "name": "Big", "kind": "video", "license": "Apache-2.0", "commercial": true,
        "reviewed": true, "vramGb": 40, "diskGb": 30, "python": {"torch": true}, "inputs": [], "output": "video"}).to_string()).unwrap();
    s.models
        .set_system_for_tests(Some(system(24.0, 16.0, 300.0)));
    // Too big here: refused for agents and people alike, with the reason.
    for who in [agent(), human()] {
        let r = s
            .core
            .api(
                "POST",
                "/api/models/big-test/install",
                Some(json!({"actor": who})),
            )
            .await;
        assert_eq!(
            (r.status, r.json()["error"]["code"].as_str()),
            (409, Some("TooBig")),
            "{}",
            r.text()
        );
        assert!(
            r.json()["error"]["message"]
                .as_str()
                .unwrap()
                .contains("40 GB"),
            "{}",
            r.text()
        );
    }
    // A verified model that fits: the agent may install it (decided 2026-12-06).
    let r = s
        .core
        .api(
            "POST",
            "/api/models/whisper-test/install",
            Some(json!({"actor": agent()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

/// A PC with no GPU OVS can use (here an AMD card, which has no backend yet): a model whose recipe runs on the CPU
/// says so, and its install gets PyTorch's CPU build, not the CUDA one. Back on an NVIDIA GPU, the CUDA build replaces
/// it.
#[tokio::test(flavor = "multi_thread")]
async fn without_a_usable_gpu_a_cpu_model_installs_pytorchs_cpu_build() {
    let s = setup().await;
    let recipe = s.recipes.path().join("whisper-test").join("recipe.json");
    let mut r: Value = serde_json::from_str(&std::fs::read_to_string(&recipe).unwrap()).unwrap();
    r["platforms"]["windows-none"] = json!("slower");
    r["platforms"]["linux-none"] = json!("slower");
    std::fs::write(&recipe, r.to_string()).unwrap();
    let amd = ovs_core::models::sysinfo::SystemInfo {
        gpu: ovs_core::models::gpu::Gpu {
            vendor: "amd".into(),
            name: "AMD Radeon RX 7900 XTX".into(),
            vram_gb: 24.0,
        },
        ..system(0.0, 32.0, 300.0)
    };
    s.models.set_system_for_tests(Some(amd));
    let list = s.core.api("GET", "/api/models", None).await.json();
    let card = list["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "whisper-test")
        .unwrap()
        .clone();
    assert_eq!(card["fit"], "cpu", "{card}");

    let torch_call = |s: &Setup| {
        s.engine
            .calls
            .lock()
            .unwrap()
            .iter()
            .find(|(_, a, _)| a.contains(&"torch".to_string()))
            .map(|(_, a, _)| a.clone())
    };
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    assert_eq!(
        job_done(&s.core, job["id"].as_str().unwrap()).await["state"],
        "done"
    );
    let args = torch_call(&s).expect("PyTorch installed");
    assert!(
        args.contains(&ovs_core::models::install::TORCH_INDEX_CPU.to_string()),
        "{args:?}"
    );
    assert!(!args.contains(&ovs_core::models::install::TORCH_INDEX_CUDA.to_string()));

    // The same environment on an NVIDIA GPU: the CUDA build replaces the CPU one.
    s.engine.calls.lock().unwrap().clear();
    s.models
        .set_system_for_tests(Some(system(24.0, 64.0, 300.0)));
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    assert_eq!(
        job_done(&s.core, job["id"].as_str().unwrap()).await["state"],
        "done"
    );
    let args = torch_call(&s).expect("PyTorch installed again");
    assert!(
        args.contains(&ovs_core::models::install::TORCH_INDEX_CUDA.to_string()),
        "{args:?}"
    );
    assert!(
        args.iter()
            .any(|a| a.starts_with("torch==") && a.ends_with("+cu128")),
        "{args:?}"
    );
}

/// A Mac with Apple's chip: PyTorch comes from PyPI in the Mac's own build, one small wheel, and the job says so. A model
/// nobody tried there is offered as untested; an Intel Mac gets the reason and nothing is installed.
#[tokio::test(flavor = "multi_thread")]
async fn on_a_mac_a_model_installs_the_macs_pytorch() {
    use ovs_core::models::{gpu::Gpu, sysinfo::SystemInfo};
    let mac = |gpu| SystemInfo {
        os: "macos".into(),
        gpu,
        ..system(0.0, 32.0, 300.0)
    };
    let s = setup().await;
    let recipe = s.recipes.path().join("whisper-test").join("recipe.json");
    let mut r: Value = serde_json::from_str(&std::fs::read_to_string(&recipe).unwrap()).unwrap();
    r["platforms"]["mac"] = json!("untested");
    std::fs::write(&recipe, r.to_string()).unwrap();

    s.models.set_system_for_tests(Some(mac(Gpu::none())));
    let r = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let why = r.json()["error"]["message"].as_str().unwrap().to_string();
    assert!(why.contains("a Mac with an Apple chip"), "{why}");
    assert!(s.engine.calls.lock().unwrap().is_empty());

    let chip = Gpu::apple("Apple M1 Pro", 32.0).unwrap();
    s.models.set_system_for_tests(Some(mac(chip)));
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    let done = job_done(&s.core, job["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    let calls = s.engine.calls.lock().unwrap().clone();
    let (_, args, _) = calls
        .iter()
        .find(|(_, a, _)| a.contains(&"torch".to_string()))
        .expect("PyTorch installed");
    let index = ovs_core::models::install::TORCH_INDEX_PYPI.to_string();
    assert!(args.contains(&index), "{args:?}");
    assert!(
        args.iter()
            .any(|a| a.starts_with("torch==") && !a.contains('+')),
        "{args:?}"
    );
    let log = done["log"].to_string();
    assert!(
        log.contains("Installing PyTorch for your Mac (about 110 MB)"),
        "{log}"
    );
    // What Apple's chip cannot do yet runs on the processor; without this PyTorch gives up.
    let fallback = ("PYTORCH_ENABLE_MPS_FALLBACK".to_string(), "1".to_string());
    let envs = s.engine.envs.lock().unwrap().clone();
    let engine: Vec<_> = envs
        .iter()
        .filter(|(a, _, _)| a.contains(&"ovs_engine".to_string()))
        .collect();
    assert!(!engine.is_empty());
    assert!(engine.iter().all(|(_, env, _)| env.contains(&fallback)));
}

/// The packages one install of `whisper-test` (which asks for transformers>=5) names, with the environment `freeze`.
async fn installed_into(freeze: &str, clash: bool) -> (Vec<Vec<String>>, Setup) {
    let s = setup().await;
    let recipe = s.recipes.path().join("whisper-test").join("recipe.json");
    let mut r: Value = serde_json::from_str(&std::fs::read_to_string(&recipe).unwrap()).unwrap();
    r["python"]["packages"] = json!(["transformers>=5", "numpy"]);
    std::fs::write(&recipe, r.to_string()).unwrap();
    if !freeze.is_empty() {
        let py = s.models.paths.python();
        std::fs::create_dir_all(py.parent().unwrap()).unwrap();
        std::fs::write(&py, "").unwrap();
        let torch = format!(
            "torch torchvision\n{}",
            ovs_core::models::install::TORCH_INDEX_CUDA
        );
        std::fs::write(s.models.paths.env().join(".ovs-torch"), torch).unwrap();
    }
    *s.engine.freeze.lock().unwrap() = (freeze.to_string(), clash);
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    let j = job_done(&s.core, job["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let calls = s.engine.calls.lock().unwrap().clone();
    let pips = calls
        .into_iter()
        .map(|(_, a, _)| a)
        .filter(|a| a.len() > 1 && a[0] == "pip" && a[1] == "install")
        .collect();
    (pips, s)
}

fn names(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

/// A new environment gets the versions OVS fixed, each with its hash, wheels only and nothing uv would add by itself;
/// uv reads no setting of the user's.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_environment_gets_fixed_versions_with_hashes() {
    let (pips, s) = installed_into("", false).await;
    for a in &pips {
        for want in ["--no-deps", "--require-hashes", "--only-binary", ":all:"] {
            assert!(names(a, want), "{want}: {a:?}");
        }
    }
    // PyTorch's own index for PyTorch only; what it needs comes from PyPI.
    let (torch, pypi): (Vec<&Vec<String>>, Vec<&Vec<String>>) =
        pips.iter().partition(|a| names(a, "torch"));
    assert!(!torch.is_empty() && !pypi.is_empty(), "{pips:?}");
    assert!(torch.iter().all(|a| !names(a, "sympy")), "{torch:?}");
    for n in [
        "sympy",
        "transformers",
        "numpy",
        "huggingface-hub",
        "tokenizers",
    ] {
        assert!(pypi.iter().any(|a| names(a, n)), "{n}: {pypi:?}");
    }
    let envs = s.engine.envs.lock().unwrap().clone();
    let uv: Vec<&EnvCall> = envs
        .iter()
        .filter(|e| e.0[0] == "pip" || e.0[0] == "venv")
        .collect();
    assert!(uv.len() > 2);
    for (a, set, _) in uv {
        assert!(
            set.contains(&("UV_NO_CONFIG".into(), "1".into())),
            "{a:?} {set:?}"
        );
        // Each repository keeps its own files: OVS measures, checks, moves and deletes them there.
        assert!(
            set.contains(&("HF_HUB_DISABLE_SHARED_BLOBS".into(), "1".into())),
            "{a:?} {set:?}"
        );
    }
}

/// An environment made by an earlier OVS keeps its versions: a later install adds what is missing and moves nothing.
/// Only when that does not go together, or something there is too old for the model, do OVS's packages move, all of them.
#[tokio::test(flavor = "multi_thread")]
async fn an_environment_that_is_there_keeps_its_versions() {
    let have = "huggingface-hub==1.2.0\nmine==3.0\nnumpy==2.1.0\ntimm==1.0.15\ntorch==2.7.0+cu128\ntorchvision==0.22.0+cu128\ntransformers==5.0.0\n";
    let (pips, _s) = installed_into(have, false).await;
    assert_eq!(pips.len(), 1, "{pips:?}");
    assert!(names(&pips[0], "tokenizers"), "{pips:?}");
    for n in [
        "huggingface-hub",
        "numpy",
        "timm",
        "torch",
        "torchvision",
        "transformers",
    ] {
        assert!(!names(&pips[0], n), "{n}: {pips:?}");
    }

    let all = |pips: &[Vec<String>]| {
        for n in [
            "huggingface-hub",
            "numpy",
            "timm",
            "torch",
            "torchvision",
            "transformers",
        ] {
            assert!(pips.iter().any(|a| names(a, n)), "{n}: {pips:?}");
        }
        assert!(!pips.iter().any(|a| names(a, "mine")), "{pips:?}");
    };
    let (pips, _s) = installed_into(have, true).await;
    all(&pips[1..]);
    let (pips, _s) = installed_into(
        &have.replace("transformers==5.0.0", "transformers==4.57.1"),
        false,
    )
    .await;
    all(&pips);
}

/// A package OVS has no fixed version for (a recipe of the online list) may add packages but not move one; one that is
/// there from an address, whose version cannot be held, does not stop it.
#[tokio::test(flavor = "multi_thread")]
async fn a_package_out_of_the_lock_moves_nothing() {
    let s = setup().await;
    let recipe = s.recipes.path().join("whisper-test").join("recipe.json");
    let mut r: Value = serde_json::from_str(&std::fs::read_to_string(&recipe).unwrap()).unwrap();
    r["python"]["packages"] = json!(["not-in-the-lock==1.0"]);
    std::fs::write(&recipe, r.to_string()).unwrap();
    let have = "huggingface-hub==1.2.0\nmine @ git+https://example.com/mine\ntransformers==5.0.0\n";
    *s.engine.freeze.lock().unwrap() = (have.to_string(), false);
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    let j = job_done(&s.core, job["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let calls = s.engine.calls.lock().unwrap().clone();
    let (_, a, _) = calls
        .iter()
        .find(|(_, a, _)| names(a, "not-in-the-lock==1.0"))
        .unwrap();
    assert!(
        names(a, "--only-binary") && names(a, "--constraint"),
        "{a:?}"
    );
    let held = s.engine.constraints.lock().unwrap().clone();
    assert_eq!(held, ["huggingface-hub==1.2.0\ntransformers==5.0.0\n"]);
}

/// Every package of a shipped recipe or family has a fixed version on every system PyTorch runs on.
#[test]
fn every_shipped_package_is_locked() {
    let (list, _) = ovs_core::models::recipe::load_recipes(&repo_root().join("recipes"));
    let (families, _) = ovs_core::models::family::load_families(&repo_root().join("families"));
    let mut reqs: Vec<String> = list
        .iter()
        .flat_map(|r| r.python.packages.clone())
        .collect();
    reqs.extend(
        families
            .values()
            .flat_map(|f| f.packages.iter().map(|p| p.name.clone())),
    );
    reqs.extend(
        [
            "torch",
            "torchvision",
            ovs_core::models::install::HF_HUB,
            ovs_core::models::install::PEFT,
        ]
        .map(String::from),
    );
    let runners = ovs_core::models::runners::RUNNERS.iter();
    reqs.extend(runners.flat_map(|r| r.packages).map(|p| p.to_string()));
    for (at, lock) in ovs_core::models::locks::all() {
        for r in &reqs {
            assert!(
                lock.name_of(r).is_some(),
                "{at}: {r} (node scripts/lock-python.mjs)"
            );
        }
    }
}

/// An environment set up before torchvision was part of it gets torchvision on the next install.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_env_gets_torchvision() {
    let s = setup().await;
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    assert_eq!(
        job_done(&s.core, job["id"].as_str().unwrap()).await["state"],
        "done"
    );
    let marker = s.models.paths.env().join(".ovs-torch");
    std::fs::write(&marker, ovs_core::models::install::TORCH_INDEX_CUDA).unwrap();
    s.engine.calls.lock().unwrap().clear();
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    assert_eq!(
        job_done(&s.core, job["id"].as_str().unwrap()).await["state"],
        "done"
    );
    let calls = s.engine.calls.lock().unwrap().clone();
    assert!(
        calls
            .iter()
            .any(|(_, a, _)| a.contains(&"torchvision".to_string())),
        "{calls:?}"
    );
    // Once it is there, it is not installed again.
    s.engine.calls.lock().unwrap().clear();
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    assert_eq!(
        job_done(&s.core, job["id"].as_str().unwrap()).await["state"],
        "done"
    );
    assert!(
        !s.engine
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|(_, a, _)| a.contains(&"torchvision".to_string()))
    );
}

/// A word for what a model does ("background") also searches Hugging Face by that kind of model, and models installed
/// here show only when they match the words.
#[tokio::test(flavor = "multi_thread")]
async fn searching_by_what_a_model_does() {
    let s = setup_with(Arc::new(hub())).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "facebook/sam2.1-hiera-large", "actor": human()})),
        )
        .await;
    assert_eq!(
        job_done(&s.core, r.json()["id"].as_str().unwrap()).await["state"],
        "done"
    );
    let ids = |v: Value| -> Vec<String> {
        v["cards"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap().to_string())
            .collect()
    };
    let found = ids(s
        .core
        .api("GET", "/api/models/store?q=background", None)
        .await
        .json());
    assert!(
        found.contains(&"hf--zhengpeng7--birefnet".to_string()),
        "{found:?}"
    );
    assert!(
        !found.contains(&"hf--facebook--sam2.1-hiera-large".to_string()),
        "{found:?}"
    );
    let by_cap = ids(s
        .core
        .api(
            "GET",
            "/api/models/store?source=hf&capability=remove-background",
            None,
        )
        .await
        .json());
    assert_eq!(by_cap, vec!["hf--zhengpeng7--birefnet"]);
    // The installed SAM still shows for its own words.
    let sam = ids(s
        .core
        .api("GET", "/api/models/store?source=installed&q=mask", None)
        .await
        .json());
    assert_eq!(sam, vec!["hf--facebook--sam2.1-hiera-large"]);
}

/// Spec: code nobody allowed never runs, and agents never allow code. An agent cannot reinstall an installed model;
/// a new commit upstream becomes a request to the user, and the user's yes installs only the commit they were shown.
#[tokio::test(flavor = "multi_thread")]
async fn agent_cannot_bring_in_new_code_for_an_installed_model() {
    let hub = Arc::new(Moving {
        inner: hub(),
        repo: "ZhengPeng7/BiRefNet",
        sha: Mutex::new(None),
    });
    let s = setup_with(hub.clone()).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let ask = |who: Value| {
        s.core.api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "ZhengPeng7/BiRefNet", "allowCode": true, "actor": who})),
        )
    };
    let r = ask(human()).await;
    assert_eq!(
        job_done(&s.core, r.json()["id"].as_str().unwrap()).await["state"],
        "done"
    );
    let r = ask(agent()).await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("AlreadyInstalled")),
        "{}",
        r.text()
    );
    // New code upstream: the agent's ask goes to the user, and nothing runs meanwhile.
    *hub.sha.lock().unwrap() = Some(sha_of("new code"));
    s.models.forget_hub_cache();
    s.engine.calls.lock().unwrap().clear();
    let r = ask(agent()).await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("NeedsApproval")),
        "{}",
        r.text()
    );
    assert!(s.engine.calls.lock().unwrap().is_empty());
    let list = s
        .core
        .api("GET", "/api/models/approvals", None)
        .await
        .json();
    assert_eq!(list["approvals"][0]["revision"], sha_of("new code"));
    // It moves again before the user answers: their yes installs nothing they did not see.
    *hub.sha.lock().unwrap() = Some(sha_of("newer code"));
    s.models.forget_hub_cache();
    let id = list["approvals"][0]["id"].as_str().unwrap().to_string();
    let r = s
        .core
        .api(
            "POST",
            &format!("/api/models/approvals/{id}"),
            Some(json!({"approve": true})),
        )
        .await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("ModelChanged")),
        "{}",
        r.text()
    );
    assert!(
        s.core
            .api("GET", "/api/models/approvals", None)
            .await
            .json()["approvals"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let recipe: Value = serde_json::from_str(
        &std::fs::read_to_string(
            s.models
                .paths
                .generated_recipes()
                .join("hf--zhengpeng7--birefnet")
                .join("recipe.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(recipe["revision"], sha_of("ZhengPeng7/BiRefNet"));
}

/// Code always runs at a pinned commit: without one from Hugging Face, a code model is not installed.
#[tokio::test(flavor = "multi_thread")]
async fn code_models_need_a_pinned_commit() {
    let hub = Arc::new(Moving {
        inner: hub(),
        repo: "ZhengPeng7/BiRefNet",
        sha: Mutex::new(Some(String::new())),
    });
    let s = setup_with(hub).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "ZhengPeng7/BiRefNet", "allowCode": true, "actor": human()})),
        )
        .await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("NoRevision")),
        "{}",
        r.text()
    );
    assert!(s.engine.calls.lock().unwrap().is_empty());
}

/// An installed model keeps the recipe it was installed with when the online list changes its entry (new files or
/// packages would not match what is on disk); models not installed get the new entry.
#[tokio::test(flavor = "multi_thread")]
async fn installed_keeps_its_recipe_when_the_list_changes_it() {
    let (s, site) = registry_setup().await;
    let key = test_key().verifying_key().to_bytes();
    publish(&site, &["reg-a", "reg-b"], false);
    ovs_core::models::registry::refresh_with_key(&s.models, "https://reg.test", &key)
        .await
        .unwrap();
    let job = s
        .core
        .api("POST", "/api/models/reg-a/install", None)
        .await
        .json();
    assert_eq!(
        job_done(&s.core, job["id"].as_str().unwrap()).await["state"],
        "done"
    );
    publish_version(&site, &["reg-a", "reg-b"], false, " v2");
    ovs_core::models::registry::refresh_with_key(&s.models, "https://reg.test", &key)
        .await
        .unwrap();
    assert_eq!(s.models.recipe("reg-a").unwrap().name, "reg-a");
    assert_eq!(s.models.recipe("reg-b").unwrap().name, "reg-b v2");
}

/// A reinstall that fails keeps the files the installed model still runs from.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_reinstall_keeps_the_installed_files() {
    let s = setup().await;
    let job = s
        .core
        .api("POST", "/api/models/whisper-test/install", None)
        .await
        .json();
    assert_eq!(
        job_done(&s.core, job["id"].as_str().unwrap()).await["state"],
        "done"
    );
    // An installed model whose next download fails (the fake engine fails on "fail/").
    let dir = s.models.paths.generated_recipes().join("hf--fail--model");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("recipe.json"), json!({"id": "hf--fail--model", "name": "m", "kind": "depth", "license": "MIT",
        "commercial": true, "vramGb": 1, "diskGb": 1, "python": {"packages": []}, "inputs": [], "output": "depth",
        "files": [{"repo": "fail/model"}], "source": "huggingface"}).to_string()).unwrap();
    std::fs::create_dir_all(s.models.paths.marker("hf--fail--model").parent().unwrap()).unwrap();
    std::fs::write(s.models.paths.marker("hf--fail--model"), "{}").unwrap();
    let files = s
        .models
        .paths
        .models()
        .join("hf")
        .join("hub")
        .join("models--fail--model");
    std::fs::create_dir_all(&files).unwrap();
    let job = s
        .core
        .api("POST", "/api/models/hf--fail--model/install", None)
        .await
        .json();
    assert_eq!(
        job_done(&s.core, job["id"].as_str().unwrap()).await["state"],
        "failed"
    );
    assert!(files.exists());
}

/// Some search results could not be read (rate limit, timeout): the rest still show, and the store says so.
#[tokio::test(flavor = "multi_thread")]
async fn unreadable_results_are_reported() {
    let sam = hf_repo(
        "facebook/sam2.1-hiera-large",
        "mask-generation",
        "transformers",
        json!(false),
        "apache-2.0",
        &[("config.json", 2000), ("model.safetensors", 900_000_000)],
    );
    let s = setup_with(Arc::new(FakeHub(vec![
        ("api/models/facebook/sam2.1-hiera-large", Some(sam.clone())),
        ("api/models/broken/sam", None),
        (
            "search=sam",
            Some(json!([sam, {"id": "broken/sam", "pipeline_tag": "mask-generation"}])),
        ),
    ])))
    .await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let r = s
        .core
        .api("GET", "/api/models/store?source=hf&q=sam", None)
        .await
        .json();
    let ids: Vec<&str> = r["cards"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["hf--facebook--sam2.1-hiera-large"]);
    assert_eq!(r["hfMissing"], 1, "{r}");
}

/// A capability nothing has: the answer names those there are.
#[tokio::test(flavor = "multi_thread")]
async fn a_capability_nobody_has_answers_with_the_names() {
    let s = setup().await;
    let of = |cap: &str| format!("/api/models/store?capability={cap}&noHf=1");
    let none = s.core.api("GET", &of("nothing-like-it"), None).await.json();
    let names = none["capabilities"].as_array().unwrap();
    assert!(
        names.contains(&json!("depth")) && names.contains(&json!("clean-sound")),
        "{none}"
    );
    let some = s.core.api("GET", &of("speech-to-text"), None).await.json();
    assert!(some.get("capabilities").is_none(), "{some}");
}

/// `noHf=1`: only what is here and verified, at once (the studio shows these while Hugging Face is searched).
#[tokio::test(flavor = "multi_thread")]
async fn local_cards_without_hugging_face() {
    let s = setup().await; // a hub with no answers: asking it would report an error
    let r = s
        .core
        .api("GET", "/api/models/store?q=whisper&noHf=1", None)
        .await
        .json();
    assert!(r.get("hfError").is_none(), "{r}");
    assert_eq!(r["cards"][0]["id"], "whisper-test");
}

/// A Hugging Face repo id becomes a folder name (hf--org--name): only plain ids are taken.
#[tokio::test(flavor = "multi_thread")]
async fn hf_install_refuses_odd_repo_ids() {
    let s = setup_with(Arc::new(hub())).await;
    for bad in ["../evil", "a/b/c", r"a\b", "org/..", "org/na me"] {
        let r = s
            .core
            .api(
                "POST",
                "/api/models/hf/install",
                Some(json!({"repo": bad, "actor": human()})),
            )
            .await;
        assert_eq!(
            (r.status, r.json()["error"]["code"].as_str()),
            (400, Some("Invalid")),
            "{bad}: {}",
            r.text()
        );
    }
}

/// Cancelling during the one trial after an install keeps the install: the model is there, its trial was skipped.
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_the_trial_keeps_the_install() {
    let s = setup_with(Arc::new(hub())).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "slow-smoke/depth", "actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    // Up to 30 s: under a full workspace test run the install steps before the trial can take seconds.
    for _ in 0..3000 {
        let j = s
            .core
            .api("GET", &format!("/api/jobs/{id}"), None)
            .await
            .json();
        if j["log"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l.as_str().unwrap_or("").contains("Trying the model once"))
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    s.core
        .api("POST", &format!("/api/jobs/{id}/cancel"), Some(json!({})))
        .await;
    let j = job_done(&s.core, &id).await;
    // The job layer calls any job stopped by its user "cancelled"; its result and log say the model is installed.
    assert_eq!(
        (
            j["result"]["installed"].as_bool(),
            j["log"].as_array().unwrap().last().unwrap().as_str()
        ),
        (
            Some(true),
            Some("The trial was stopped; the model is installed.")
        ),
        "{j}"
    );
    assert!(s.models.installed("hf--slow-smoke--depth"));
    let marker: Value = serde_json::from_str(
        &std::fs::read_to_string(s.models.paths.marker("hf--slow-smoke--depth")).unwrap(),
    )
    .unwrap();
    assert_eq!(marker["smoke"], "skipped");
}

/// An agent saves how to prompt a model, from its official documentation, and every agent sees it with the model
/// (list_models `promptNotes`); empty notes clear them, and an unknown model is refused.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_saves_prompting_notes_from_a_models_documentation() {
    let s = setup().await;
    let notes = "From the model card (https://huggingface.co/openai/whisper-large-v3-turbo): set the language for short clips.";
    let r = s
        .core
        .api(
            "PUT",
            "/api/models/whisper-test/guide",
            Some(json!({ "notes": notes })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let m = s.core.get("/api/models").await.json();
    let w = m["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "whisper-test")
        .unwrap()
        .clone();
    assert_eq!(w["promptNotes"], notes);
    assert_eq!(w["notes"], json!({ "prompting": notes }));
    // The other fields come beside it, each on its own.
    let r = s
        .core
        .api(
            "PUT",
            "/api/models/whisper-test/guide",
            Some(json!({ "notes": { "weaknesses": ["Music."], "sources": [{ "url": "https://example.com" }] } })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["promptNotes"], notes);
    assert_eq!(r.json()["notes"]["weaknesses"], json!(["Music."]));
    let r = s
        .core
        .api(
            "PUT",
            "/api/models/whisper-test/guide",
            Some(json!({ "notes": { "advice": "x" } })),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    // Saved with the model: a new core reads them back.
    assert!(
        s.models
            .paths
            .models()
            .join("guides")
            .join("whisper-test.md")
            .exists()
    );

    let r = s
        .core
        .api(
            "PUT",
            "/api/models/whisper-test/guide",
            Some(json!({ "notes": "  " })),
        )
        .await;
    assert_eq!(r.status, 200);
    let m = s.core.get("/api/models").await.json();
    let w = m["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "whisper-test")
        .unwrap()
        .clone();
    assert!(w.get("promptNotes").is_none(), "{w}");
    assert!(w.get("notes").is_none(), "{w}");

    let r = s
        .core
        .api(
            "PUT",
            "/api/models/nope/guide",
            Some(json!({ "notes": "x" })),
        )
        .await;
    assert_eq!(r.status, 404);
}

/// Frame interpolation has no Hugging Face task, so with nothing typed it asks Hugging Face nothing (an empty query
/// would only load unrelated repositories); the studio then points to the agent (write_model). The categories with a
/// task list that task's models (a_category_without_a_runner_lists_its_hugging_face_models_without_a_query).
#[tokio::test(flavor = "multi_thread")]
async fn a_category_without_a_hugging_face_task_does_not_search_hugging_face() {
    let s = setup_with(Arc::new(FakeHub(vec![]))).await;
    let r = s
        .core
        .get("/api/models/store?capability=interpolate")
        .await
        .json();
    assert!(r.get("hfError").is_none(), "{r}");
    assert_eq!(r["cards"], json!([]), "{r}");
}

/// Typing a search in such a category does search Hugging Face (the user names what they want), by that category's
/// Hugging Face task; the cards it finds say why they need the agent. A category without a Hugging Face task (frame
/// interpolation) searches the words alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_search_typed_in_a_category_without_a_runner_asks_hugging_face() {
    let fetch = Arc::new(Searches(Mutex::new(Vec::new())));
    let s = setup_with(fetch.clone()).await;
    for (cap, q, tag) in [
        ("text-to-speech", "kokoro", Some("text-to-speech")),
        (
            "speech-to-text",
            "whisper",
            Some("automatic-speech-recognition"),
        ),
        ("music", "ace", Some("text-to-audio")),
        ("upscale", "esrgan", Some("image-to-image")),
        ("interpolate", "rife", None),
    ] {
        fetch.0.lock().unwrap().clear();
        let r = s
            .core
            .api(
                "GET",
                &format!("/api/models/store?capability={cap}&q={q}"),
                None,
            )
            .await;
        assert_eq!(r.status, 200, "{cap}: {}", r.text());
        let urls = fetch.0.lock().unwrap().clone();
        let asked = urls.iter().find(|u| u.contains(&format!("search={q}")));
        assert!(asked.is_some(), "{cap}: {urls:#?}");
        match tag {
            Some(t) => assert!(
                asked.unwrap().contains(&format!("filter={t}")),
                "{cap}: {urls:#?}"
            ),
            None => assert!(!asked.unwrap().contains("filter="), "{cap}: {urls:#?}"),
        }
    }
}

/// What that search finds is listed in the category (Hugging Face matched it by the category's task), even though no
/// runner of OVS's names the category: the card says it needs the agent.
#[tokio::test(flavor = "multi_thread")]
async fn models_found_for_a_category_without_a_runner_are_listed() {
    let s = setup_with(Arc::new(FakeHub(vec![
        (
            "search=esrgan",
            Some(json!([{"id": "ai-forever/Real-ESRGAN", "pipeline_tag": "image-to-image", "library_name": "pytorch",
                         "gated": false, "downloads": 1000, "likes": 5, "cardData": {"license": "apache-2.0"}}])),
        ),
        (
            "/api/models/ai-forever/Real-ESRGAN",
            Some(json!({"id": "ai-forever/Real-ESRGAN", "sha": "abc123", "pipeline_tag": "image-to-image",
                        "library_name": "pytorch", "gated": false, "cardData": {"license": "apache-2.0"},
                        "siblings": [{"rfilename": "RealESRGAN_x4.pth"}, {"rfilename": "config.json"}]})),
        ),
    ])))
    .await;
    let r = s
        .core
        .get("/api/models/store?capability=upscale&q=esrgan")
        .await
        .json();
    let ids: Vec<&str> = r["cards"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["repo"].as_str())
        .collect();
    assert!(ids.contains(&"ai-forever/Real-ESRGAN"), "{r}");
}

// --- families: one variant per part (Open-VFX-Studio-dev specs/2026-12-09-model-engine-design.md) -----------------

/// The shipped Z-Image Turbo recipe and family, in a folder of their own (`recipes/` beside `families/`).
async fn family_setup() -> Setup {
    let root = Tmp::new("ovs-family-");
    let rd = root.path().join("recipes").join("z-image-turbo");
    let fd = root.path().join("families").join("z-image-turbo");
    std::fs::create_dir_all(&rd).unwrap();
    std::fs::create_dir_all(&fd).unwrap();
    std::fs::write(
        rd.join("recipe.json"),
        include_str!("../../../recipes/z-image-turbo/recipe.json"),
    )
    .unwrap();
    std::fs::write(
        fd.join("family.json"),
        include_str!("../../../families/z-image-turbo/family.json"),
    )
    .unwrap();
    let recipes_dir = root.path().join("recipes");
    setup_in(root, recipes_dir, Arc::new(FakeHub(vec![]))).await
}

/// Installs `id` and returns the engine's fetch request and the marker.
async fn install_family(s: &Setup, id: &str) -> (Value, Value) {
    let job = s
        .core
        .api("POST", &format!("/api/models/{id}/install"), None)
        .await;
    assert_eq!(job.status, 200, "{}", job.text());
    let done = job_done(&s.core, job.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    let calls = s.engine.calls.lock().unwrap().clone();
    let fetch = calls
        .iter()
        .find(|(_, a, _)| a.contains(&"fetch".to_string()))
        .expect("a fetch");
    let marker = std::fs::read_to_string(s.models.paths.marker(id)).unwrap();
    (
        serde_json::from_str(&fetch.2).unwrap(),
        serde_json::from_str(&marker).unwrap(),
    )
}

fn allowed(fetch: &Value) -> Vec<String> {
    fetch["files"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|f| f["allow"].as_array().cloned().unwrap_or_default())
        .map(|a| a.as_str().unwrap().to_string())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_family_installs_the_variants_that_fit_this_pc() {
    let s = family_setup().await;
    s.models
        .set_system_for_tests(Some(system(6.0, 32.0, 300.0)));
    let (fetch, marker) = install_family(&s, "z-image-turbo").await;
    let allow = allowed(&fetch);
    assert!(
        allow.contains(&"z-image-turbo-Q4_K_M.gguf".to_string()),
        "{allow:?}"
    );
    assert!(!allow.contains(&"transformer/*".to_string()), "{allow:?}");
    // The shared files come along.
    assert!(allow.contains(&"model_index.json".to_string()), "{allow:?}");
    assert_eq!(
        marker["variants"],
        json!({"transformer": ["q4"], "text_encoder": ["fp8"], "vae": ["bf16"]})
    );
    // The bf16 encoder has the same files as the fp8 one installed: it counts too.
    let have = s.models.installed_variants("z-image-turbo");
    assert_eq!(have["transformer"], vec!["q4".to_string()]);
    assert_eq!(
        have["text_encoder"],
        vec!["bf16".to_string(), "fp8".to_string()]
    );
    assert_eq!(have["vae"], vec!["bf16".to_string()]);
}

/// The job of an install is named with what comes to this PC, as the model's card says it, not with the largest weights.
#[tokio::test(flavor = "multi_thread")]
async fn a_familys_install_is_named_with_the_size_for_this_pc() {
    let mut said = Vec::new();
    for vram in [32.0, 8.0] {
        let s = family_setup().await;
        s.models
            .set_system_for_tests(Some(system(vram, 64.0, 300.0)));
        let all = s.core.api("GET", "/api/models", None).await.json();
        let card = all["models"].as_array().unwrap()[0].clone();
        let text = card["download"]["text"].as_str().unwrap().to_string();
        let path = "/api/models/z-image-turbo/install";
        let job = s.core.api("POST", path, None).await.json();
        assert_eq!(
            job["label"],
            format!("Install {} ({text})", card["name"].as_str().unwrap())
        );
        job_done(&s.core, job["id"].as_str().unwrap()).await;
        said.push(text);
    }
    assert_ne!(said[0], said[1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_family_on_a_big_gpu_installs_bf16() {
    let s = family_setup().await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let (fetch, marker) = install_family(&s, "z-image-turbo").await;
    let allow = allowed(&fetch);
    assert!(allow.contains(&"transformer/*".to_string()), "{allow:?}");
    assert!(!allow.iter().any(|a| a.ends_with(".gguf")), "{allow:?}");
    assert_eq!(marker["variants"]["transformer"], json!(["bf16"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_family_fetches_its_shared_and_variant_files_as_one_pinned_snapshot() {
    // The shared files (configs, scheduler, tokenizer) must come from the commit the weights are pinned at, into the
    // same snapshot folder the engine is told about.
    // 32 GB installs bf16 everywhere, 12 GB an fp8 transformer: both from the Tongyi-MAI repository.
    for vram in [32.0, 12.0] {
        let s = family_setup().await;
        s.models
            .set_system_for_tests(Some(system(vram, 64.0, 300.0)));
        let (fetch, _marker) = install_family(&s, "z-image-turbo").await;
        let tongyi: Vec<&Value> = fetch["files"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["repo"] == "Tongyi-MAI/Z-Image-Turbo")
            .collect();
        assert_eq!(tongyi.len(), 1, "{vram} GB: {fetch}");
        assert_eq!(
            tongyi[0]["revision"], "f332072aa78be7aecdf3ee76d5c247082da564a6",
            "{vram} GB: {fetch}"
        );
        let allow: Vec<&str> = tongyi[0]["allow"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        for want in [
            "model_index.json",
            "scheduler/*",
            "tokenizer/*",
            "transformer/config.json",
            "transformer/*",
            "text_encoder/*",
            "vae/*",
        ] {
            assert!(allow.contains(&want), "{vram} GB: {want} in {allow:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn shared_files_alone_do_not_count_as_an_installed_part() {
    let s = family_setup().await;
    let marker = s.models.paths.marker("z-image-turbo");
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    std::fs::write(
        &marker,
        json!({"id": "z-image-turbo", "packages": [], "files": [], "at": 1}).to_string(),
    )
    .unwrap();
    // The recipe's shared files (transformer/config.json among them) and the encoder's weights; no transformer weights.
    let snap = s.models.paths.models().join(
        "hf/hub/models--Tongyi-MAI--Z-Image-Turbo/snapshots/f332072aa78be7aecdf3ee76d5c247082da564a6",
    );
    for f in [
        "model_index.json",
        "scheduler/scheduler_config.json",
        "tokenizer/tokenizer.json",
        "transformer/config.json",
        "text_encoder/model.safetensors",
    ] {
        let p = snap.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "x").unwrap();
    }
    let have = s.models.installed_variants("z-image-turbo");
    assert!(!have.contains_key("transformer"), "{have:?}");
    assert_eq!(
        have["text_encoder"],
        vec!["bf16".to_string(), "fp8".to_string()]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_install_from_before_families_counts_as_bf16() {
    let s = family_setup().await;
    s.models
        .set_system_for_tests(Some(system(24.0, 64.0, 300.0)));
    // A marker as old installs wrote it, and the python it needs.
    let marker = s.models.paths.marker("z-image-turbo");
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    std::fs::write(
        &marker,
        json!({"id": "z-image-turbo", "packages": [], "files": [], "at": 1}).to_string(),
    )
    .unwrap();
    let py = s.models.paths.python();
    std::fs::create_dir_all(py.parent().unwrap()).unwrap();
    std::fs::write(&py, "").unwrap();
    // Nothing on disk yet: nothing is installed.
    assert!(s.models.installed_variants("z-image-turbo").is_empty());
    // The full diffusers folder, in the Hugging Face cache.
    let snap = s.models.paths.models().join(
        "hf/hub/models--Tongyi-MAI--Z-Image-Turbo/snapshots/f332072aa78be7aecdf3ee76d5c247082da564a6",
    );
    for d in ["transformer", "text_encoder", "vae"] {
        std::fs::create_dir_all(snap.join(d)).unwrap();
        std::fs::write(snap.join(d).join("model.safetensors"), "x").unwrap();
    }
    // bf16, and the fp8 variants made from the same files (cast when loaded).
    let have = s.models.installed_variants("z-image-turbo");
    let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(have["transformer"], ids(&["bf16", "fp8"]));
    assert_eq!(have["text_encoder"], ids(&["bf16", "fp8"]));
    assert_eq!(have["vae"], ids(&["bf16"]));
    // Generating asks for no download, and runs.
    let r = s
        .core
        .api(
            "POST",
            "/api/generate",
            Some(
                json!({"model": "z-image-turbo", "inputs": {"prompt": "a cat"}, "actor": agent()}),
            ),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    let calls = s.engine.calls.lock().unwrap().clone();
    assert!(
        !calls
            .iter()
            .any(|(_, a, _)| a.contains(&"fetch".to_string()))
    );
    // nvidia-smi says no usage here, so the run plans with the 24 GB card less the 1 GB margin (23 GB): everything bf16
    // (8.0 + 12.5 + 0.4 = 20.9 GB) would leave 2.1 GB, less than the 2.3 GB kept free to compute in, so the transformer
    // takes its fp8 variant (cast from the same files, installed) and everything is on the GPU.
    let run: Value = calls
        .iter()
        .filter(|(_, a, _)| a.last().map(String::as_str) == Some("engine"))
        .map(|(_, _, line)| serde_json::from_str::<Value>(line).unwrap())
        .find(|v| v["op"] == "run")
        .expect("a run line");
    assert_eq!(
        run["pick"],
        json!({
            "text_encoder": {"variant": "bf16", "place": "gpu"},
            "transformer": {"variant": "fp8", "place": "gpu"},
            "vae": {"variant": "bf16", "place": "gpu"}
        }),
        "{run}"
    );
}

/// The store's card of `id` on a PC with `vram` GB of GPU and 32 GB of RAM.
async fn store_card(s: &Setup, vram: f64, id: &str) -> Value {
    s.models
        .set_system_for_tests(Some(system(vram, 32.0, 300.0)));
    let r = s
        .core
        .api("GET", "/api/models/store?source=verified", None)
        .await
        .json();
    r["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap()
        .clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_store_says_a_family_fits_8_gb() {
    let s = family_setup().await;
    let card_on = |vram: f64| store_card(&s, vram, "z-image-turbo");
    // Each plans with the card less the 1 GB margin and the desktop's 0.8 GB.
    // 12 GB (10.2): Balanced parks the bf16 encoder and runs the fp8 transformer (6.3 + 0.4 VAE); that is what
    // downloads, not the recipe's own 33 GB for bf16 everywhere.
    let card = card_on(12.0).await;
    assert_eq!(card["verdict"]["status"], "installable", "{card}");
    assert_eq!(
        card["variants"],
        json!({"text_encoder": "bf16", "transformer": "fp8", "vae": "bf16"})
    );
    let size = card["sizeGb"].as_f64().unwrap();
    assert!((size - (8.05 + 24.62 + 0.17)).abs() < 1e-6, "{size}");
    // 8 GB (6.2): the fp8 encoder waits in RAM and the q4 transformer runs; a smaller download.
    let card = card_on(8.0).await;
    assert_eq!(card["verdict"]["status"], "installable", "{card}");
    assert_eq!(
        card["variants"],
        json!({"text_encoder": "fp8", "transformer": "q4", "vae": "bf16"})
    );
    let size = card["sizeGb"].as_f64().unwrap();
    assert!((size - (8.05 + 3.85 + 0.17)).abs() < 1e-6, "{size}");
    // The card it needs: 4.64 GB on the GPU (q4 4.24 + VAE 0.4) plus the margin and the desktop's share.
    let need = card["vramGb"].as_f64().unwrap();
    assert!((need - (4.64 + 1.0 + 0.8)).abs() < 1e-6, "{card}");
    // 6 GB (4.2): the same variants, but the transformer streams from RAM: it runs, slowly.
    let card = card_on(6.0).await;
    assert_eq!(card["verdict"]["status"], "slow", "{card}");
    assert_eq!(card["variants"]["transformer"], "q4");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_judges_a_family_by_what_this_pc_would_install() {
    let s = family_setup().await;
    s.models
        .set_system_for_tests(Some(system(6.0, 32.0, 300.0)));
    let (_, list) = s.models.list().await;
    let z = list
        .iter()
        .find(|m| m.recipe.id == "z-image-turbo")
        .unwrap();
    // Not the recipe's own bf16 figure (too big for 6 GB): the q4 transformer needs a 6.44 GB card to stay on the
    // GPU (4.64 + the 1 GB margin + the desktop's 0.8 GB), so on 6 GB it runs, slowly.
    assert_ne!(z.fit, "tooBig");
    assert_eq!(z.fit, "tight");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unreadable_variants_record_is_not_guessed_as_bf16() {
    let s = family_setup().await;
    let marker = s.models.paths.marker("z-image-turbo");
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    std::fs::write(
        &marker,
        json!({"id": "z-image-turbo", "variants": "oops", "at": 1}).to_string(),
    )
    .unwrap();
    // bf16 files are on disk, yet the damaged record claims nothing.
    let snap = s.models.paths.models().join(
        "hf/hub/models--Tongyi-MAI--Z-Image-Turbo/snapshots/f332072aa78be7aecdf3ee76d5c247082da564a6",
    );
    std::fs::create_dir_all(snap.join("transformer")).unwrap();
    std::fs::write(snap.join("transformer").join("m.safetensors"), "x").unwrap();
    assert!(s.models.installed_variants("z-image-turbo").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_family_fails_the_install_before_any_environment_work() {
    let s = family_setup().await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    std::fs::remove_dir_all(s.recipes.path().join("families")).unwrap();
    let job = s
        .core
        .api("POST", "/api/models/z-image-turbo/install", None)
        .await;
    assert_eq!(job.status, 200, "{}", job.text());
    let done = job_done(&s.core, job.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "failed", "{done}");
    assert!(done.to_string().contains("family"), "{done}");
    let calls = s.engine.calls.lock().unwrap().clone();
    assert!(
        !calls.iter().any(|(_, a, _)| matches!(
            a.first().map(String::as_str),
            Some("venv" | "pip")
        ) || a.contains(&"fetch".to_string())),
        "{calls:?}"
    );
    assert!(!s.models.paths.marker("z-image-turbo").exists());
}

// --- the token reaches only the download step (stage 2a, task 3) -----------------------------------------------

/// Adds a recipe (a copy of the captions test model) whose model files are `files`.
fn add_recipe(s: &Setup, id: &str, files: Value) {
    let dir = s.recipes.path().join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("recipe.json"),
        json!({
            "id": id, "name": id, "kind": "captions", "capabilities": ["speech-to-text"],
            "license": "MIT", "commercial": true, "reviewed": true, "vramGb": 6, "diskGb": 2,
            "platforms": {"windows-nvidia": "works", "linux-nvidia": "works"},
            "python": {"packages": ["transformers==4.0"], "torch": true},
            "files": files,
            "inputs": [{"id": "audio", "type": "asset", "label": "Audio", "required": true, "accepts": ["audio", "video"]}],
            "output": "captions"
        })
        .to_string(),
    )
    .unwrap();
}

async fn install_model(s: &Setup, id: &str) -> Value {
    let r = s
        .core
        .api("POST", &format!("/api/models/{id}/install"), None)
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    job_done(&s.core, r.json()["id"].as_str().unwrap()).await
}

/// The environment of each spawn whose args include `cmd`.
fn envs_of(s: &Setup, cmd: &str) -> Vec<EnvCallView> {
    s.engine
        .envs
        .lock()
        .unwrap()
        .iter()
        .filter(|(a, _, _)| a.iter().any(|x| x == cmd))
        .map(|(_, e, r)| EnvCallView {
            env: e.clone(),
            removed: r.clone(),
        })
        .collect()
}

struct EnvCallView {
    env: Vec<(String, String)>,
    removed: Vec<String>,
}
impl EnvCallView {
    fn get(&self, k: &str) -> Option<&str> {
        self.env
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn fetch_gets_the_token_only_for_gated_repos() {
    // The hub knows the ungated one too (a connected install reads it to see whether it is gated).
    let mut inner = hub();
    inner.0.push((
        "api/models/openai/whisper-large-v3-turbo",
        Some(hf_repo(
            "openai/whisper-large-v3-turbo",
            "automatic-speech-recognition",
            "transformers",
            json!(false),
            "mit",
            &[("config.json", 10)],
        )),
    ));
    let s = setup_with(Arc::new(Account {
        inner,
        terms_accepted: true,
        revoked: false,
        tokens: Mutex::new(Vec::new()),
        probed: Mutex::new(Vec::new()),
    }))
    .await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    connect(&s);
    // Marked gated; found gated by the hub read only (not marked); not gated at all (the hub says so).
    add_recipe(
        &s,
        "marked",
        json!([{"repo": "facebook/sam3", "gated": true}]),
    );
    add_recipe(&s, "found", json!([{"repo": "facebook/sam3"}]));
    for id in ["marked", "found", "whisper-test"] {
        let done = install_model(&s, id).await;
        assert_eq!(done["state"], "done", "{id}: {done}");
    }
    let fetches = envs_of(&s, "fetch");
    assert_eq!(fetches.len(), 3);
    assert_eq!(fetches[0].get("HF_TOKEN"), Some("hf_test_token"));
    assert_eq!(fetches[1].get("HF_TOKEN"), Some("hf_test_token"));
    assert_eq!(fetches[2].get("HF_TOKEN"), None);
    // The token goes to huggingface.co only: an inherited HF_ENDPOINT (a mirror) is dropped from every fetch, and
    // the one handed a token is pinned to Hugging Face.
    for f in &fetches {
        assert!(
            f.removed.contains(&"HF_ENDPOINT".to_string()),
            "{:?}",
            f.removed
        );
    }
    assert_eq!(
        fetches[0].get("HF_ENDPOINT"),
        Some("https://huggingface.co")
    );
    assert_eq!(
        fetches[1].get("HF_ENDPOINT"),
        Some("https://huggingface.co")
    );
    assert_eq!(fetches[2].get("HF_ENDPOINT"), None);
    // Without an account the gated install is refused before any download; the ungated one is unchanged.
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_read_that_fails_while_connected_fails_the_install_with_the_hub_error() {
    // The hub cannot be read for the repository (503), and the recipe does not say it is gated: the install does
    // not guess (no token, then a misleading "needs your account" from the download) but says Hugging Face failed.
    let hub = Arc::new(Account {
        inner: FakeHub(vec![("api/models/down/repo", None)]),
        terms_accepted: true,
        revoked: false,
        tokens: Mutex::new(Vec::new()),
        probed: Mutex::new(Vec::new()),
    });
    let s = setup_with(hub).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    connect(&s);
    add_recipe(&s, "down", json!([{"repo": "down/repo"}]));
    let done = install_model(&s, "down").await;
    assert_eq!(done["state"], "failed", "{done}");
    assert!(done.get("errorCode").is_none(), "{done}");
    let e = done["error"].as_str().unwrap();
    assert!(e.contains("down/repo") && e.contains("Hugging Face"), "{e}");
    assert!(envs_of(&s, "fetch").is_empty(), "nothing was downloaded");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gated_hugging_face_model_s_recipe_says_gated() {
    let s = setup_with(account_hub(true)).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    connect(&s);
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "facebook/sam3", "actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    let all = s.core.api("GET", "/api/models", None).await.json();
    let sam = all
        .as_array()
        .or_else(|| all["models"].as_array())
        .unwrap()
        .iter()
        .find(|m| m["id"] == "hf--facebook--sam3")
        .cloned()
        .unwrap();
    assert_eq!(sam["files"][0]["gated"], true, "{sam}");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_engine_process_gets_the_token() {
    let s = setup_with(account_hub(true)).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    connect(&s);
    add_recipe(
        &s,
        "marked",
        json!([{"repo": "facebook/sam3", "gated": true}]),
    );
    assert_eq!(install_model(&s, "marked").await["state"], "done");
    let g = s
        .core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "marked", "inputs": {"audio": "av"}, "actor": human()})),
        )
        .await;
    assert_eq!(g.status, 200, "{}", g.text());
    assert_eq!(
        job_done(&s.core, g.json()["id"].as_str().unwrap()).await["state"],
        "done"
    );
    // An agent-made/Hugging Face model's smoke test (and its gated download).
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "facebook/sam3", "actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        job_done(&s.core, r.json()["id"].as_str().unwrap()).await["state"],
        "done"
    );
    let all: Vec<(Vec<String>, EnvCallView)> = s
        .engine
        .envs
        .lock()
        .unwrap()
        .iter()
        .map(|(a, e, r)| {
            (
                a.clone(),
                EnvCallView {
                    env: e.clone(),
                    removed: r.clone(),
                },
            )
        })
        .collect();
    let python_steps: Vec<_> = all
        .iter()
        .filter(|(a, _)| a.iter().any(|x| x == "ovs_engine"))
        .collect();
    assert!(
        python_steps
            .iter()
            .any(|(a, _)| a.contains(&"generate".to_string()))
    );
    assert!(
        python_steps
            .iter()
            .any(|(a, _)| a.contains(&"smoke".to_string()))
    );
    for (args, e) in &all {
        let fetch = args.contains(&"fetch".to_string());
        // Every OVS process ignores a token Hugging Face's own tools saved, and an inherited one is dropped.
        if args
            .iter()
            .any(|x| x == "ovs_engine" || x == "pip" || x == "venv")
        {
            assert_eq!(
                e.get("HF_HUB_DISABLE_IMPLICIT_TOKEN"),
                Some("1"),
                "{args:?}"
            );
            assert!(e.removed.contains(&"HF_TOKEN".to_string()), "{args:?}");
            assert!(
                e.removed.contains(&"HUGGING_FACE_HUB_TOKEN".to_string()),
                "{args:?}"
            );
            assert!(e.removed.contains(&"HF_ENDPOINT".to_string()), "{args:?}");
        }
        if !fetch {
            assert_eq!(e.get("HF_TOKEN"), None, "{args:?}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_token_never_appears_in_a_job_log() {
    let s = setup_with(account_hub(true)).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    connect(&s);
    add_recipe(
        &s,
        "marked",
        json!([{"repo": "facebook/sam3", "gated": true}]),
    );
    // The fake download prints a line with the token it was given (a library can): the job log hides it.
    let done = install_model(&s, "marked").await;
    assert_eq!(done["state"], "done", "{done}");
    assert!(
        envs_of(&s, "fetch")[0].get("HF_TOKEN").is_some(),
        "the fetch got a token"
    );
    assert!(!done.to_string().contains("hf_test_token"), "{done}");
    assert!(
        done["log"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l.as_str().is_some_and(|l| l.contains("Authorization"))),
        "the line itself is kept: {done}"
    );
    let jobs = s.core.api("GET", "/api/jobs", None).await;
    assert!(!jobs.text().contains("hf_test_token"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gated_model_keeps_working_after_disconnect() {
    let s = setup_with(account_hub(true)).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    connect(&s);
    add_recipe(
        &s,
        "marked",
        json!([{"repo": "facebook/sam3", "gated": true}]),
    );
    assert_eq!(install_model(&s, "marked").await["state"], "done");
    let del = s
        .core
        .api("DELETE", "/api/accounts/huggingface", None)
        .await;
    assert_eq!(del.status, 200, "{}", del.text());
    let g = s
        .core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "marked", "inputs": {"audio": "av"}, "actor": human()})),
        )
        .await;
    assert_eq!(g.status, 200, "{}", g.text());
    let done = job_done(&s.core, g.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["result"]["captions"], 2, "{done}");
    // Only a new download needs the account again.
    let again = s.core.api("POST", "/api/models/marked/install", None).await;
    assert_eq!(again.json()["error"]["code"], "NeedsAccount");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_renewal_says_so_and_downloads_nothing() {
    // Connected, but the sign-in has run out and Hugging Face cannot be asked for a new one (the fake has no token
    // endpoint): not "connect your account", and no download.
    let s = setup_with(account_hub(true)).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let mut c = ovs_core::secrets::HfCredential::pasted("hf_old_token");
    c.via = ovs_core::secrets::HfVia::SignIn;
    c.expires_at = Some(1);
    c.refresh_token = Some("refresh".into());
    ovs_core::secrets::write_hf(&*s.secrets, &c).unwrap();
    add_recipe(
        &s,
        "marked",
        json!([{"repo": "facebook/sam3", "gated": true}]),
    );
    // A repository marked gated is read first, when the install is asked for.
    let r = s.core.api("POST", "/api/models/marked/install", None).await;
    let e = &r.json()["error"];
    assert_eq!((r.status, e["code"].as_str()), (502, Some("RenewFailed")));
    assert_eq!(
        e["message"],
        "Could not renew your Hugging Face sign-in (Hugging Face did not answer). Try again in a moment."
    );
    assert!(envs_of(&s, "fetch").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_renewal_before_the_download_fails_the_job_without_downloading() {
    // Not marked gated: found gated only when the job runs.
    let s = setup_with(refusing_hub()).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let mut c = ovs_core::secrets::HfCredential::pasted("hf_old_token");
    c.via = ovs_core::secrets::HfVia::SignIn;
    c.expires_at = Some(1);
    c.refresh_token = Some("refresh".into());
    ovs_core::secrets::write_hf(&*s.secrets, &c).unwrap();
    add_recipe(&s, "forgot", json!([{"repo": "refuse-401/gated"}]));
    let done = install_model(&s, "forgot").await;
    assert_eq!(done["state"], "failed", "{done}");
    assert_eq!(done["errorCode"], "RenewFailed", "{done}");
    assert_eq!(
        done["error"],
        "Could not renew your Hugging Face sign-in (Hugging Face did not answer). Try again in a moment."
    );
    assert!(envs_of(&s, "fetch").is_empty());
    assert!(!s.models.installed("forgot"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expired_sign_in_without_refresh_still_says_connect() {
    let s = setup_with(account_hub(true)).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let mut c = ovs_core::secrets::HfCredential::pasted("hf_old_token");
    c.via = ovs_core::secrets::HfVia::SignIn;
    c.expires_at = Some(1);
    ovs_core::secrets::write_hf(&*s.secrets, &c).unwrap();
    add_recipe(
        &s,
        "marked",
        json!([{"repo": "facebook/sam3", "gated": true}]),
    );
    let r = s.core.api("POST", "/api/models/marked/install", None).await;
    let code = if r.status == 200 {
        job_done(&s.core, r.json()["id"].as_str().unwrap()).await["errorCode"].clone()
    } else {
        r.json()["error"]["code"].clone()
    };
    assert_eq!(code, "NeedsAccount");
    assert!(envs_of(&s, "fetch").is_empty());
}

/// The hub knows one gated repository (so the install sends the token), and the engine's fetch is refused anyway.
fn refusing_hub() -> Arc<Account> {
    let mut canned = vec![];
    for id in ["refuse-401/gated", "refuse-403/gated"] {
        canned.push((
            Box::leak(format!("api/models/{id}").into_boxed_str()) as &'static str,
            Some(hf_repo(
                id,
                "automatic-speech-recognition",
                "transformers",
                json!("auto"),
                "mit",
                &[("config.json", 10)],
            )),
        ));
    }
    Arc::new(Account {
        inner: FakeHub(canned),
        terms_accepted: true,
        revoked: false,
        tokens: Mutex::new(Vec::new()),
        probed: Mutex::new(Vec::new()),
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_refused_with_401_says_connect_again() {
    let s = setup_with(refusing_hub()).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    connect(&s);
    // Not marked gated (the author forgot): the engine's fetch is where Hugging Face says no.
    add_recipe(&s, "forgot", json!([{"repo": "refuse-401/gated"}]));
    let done = install_model(&s, "forgot").await;
    assert_eq!(done["state"], "failed", "{done}");
    let e = done["error"].as_str().unwrap();
    assert!(e.contains("Connect it again in Settings › Accounts"), "{e}");
    assert!(
        !e.contains("hf_test_token") && !e.contains('?') && !e.contains("http"),
        "{e}"
    );
    // Structured, so the studio needs no English parsing: connect again in Settings, no page to open.
    assert_eq!(done["errorCode"], "NeedsAccount", "{done}");
    assert_eq!(done["errorSettings"], "accounts", "{done}");
    assert!(done.get("errorUrl").is_none(), "{done}");
    assert!(!s.models.installed("forgot"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_refused_with_401_and_no_account_says_connect() {
    let s = setup_with(refusing_hub()).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    add_recipe(&s, "forgot", json!([{"repo": "refuse-401/gated"}]));
    let done = install_model(&s, "forgot").await;
    assert_eq!(done["state"], "failed", "{done}");
    let e = done["error"].as_str().unwrap();
    assert!(e.contains("needs your Hugging Face account"), "{e}");
    assert!(!e.contains("http"), "{e}");
    assert_eq!(done["errorCode"], "NeedsAccount", "{done}");
    assert_eq!(done["errorUrl"], "https://huggingface.co/refuse-401/gated");
    assert_eq!(done["errorSettings"], "accounts");
    assert_eq!(envs_of(&s, "fetch")[0].get("HF_TOKEN"), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_refused_with_403_says_accept_the_terms() {
    let s = setup_with(refusing_hub()).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    connect(&s);
    add_recipe(&s, "forgot", json!([{"repo": "refuse-403/gated"}]));
    let done = install_model(&s, "forgot").await;
    assert_eq!(done["state"], "failed", "{done}");
    let e = done["error"].as_str().unwrap();
    assert!(
        e.contains("Accept refuse-403/gated's terms on its Hugging Face page"),
        "{e}"
    );
    assert!(!e.contains("http") && !e.contains("hf_test_token"), "{e}");
    assert_eq!(done["errorCode"], "AcceptTerms", "{done}");
    assert_eq!(done["errorUrl"], "https://huggingface.co/refuse-403/gated");
    assert!(done.get("errorSettings").is_none(), "{done}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_refused_with_403_and_no_account_says_connect() {
    // No token was sent: accepting terms cannot help before the account is connected.
    let s = setup_with(refusing_hub()).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    add_recipe(&s, "forgot", json!([{"repo": "refuse-403/gated"}]));
    let done = install_model(&s, "forgot").await;
    assert_eq!(done["state"], "failed", "{done}");
    assert_eq!(done["errorCode"], "NeedsAccount", "{done}");
    assert_eq!(done["errorSettings"], "accounts", "{done}");
    assert_eq!(envs_of(&s, "fetch")[0].get("HF_TOKEN"), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_refused_with_403_for_a_token_without_gated_read_says_so() {
    let s = setup_with(refusing_hub()).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let mut c = ovs_core::secrets::HfCredential::pasted("hf_test_token");
    c.gated_read = Some(false);
    ovs_core::secrets::write_hf(&*s.secrets, &c).unwrap();
    add_recipe(&s, "forgot", json!([{"repo": "refuse-403/gated"}]));
    let done = install_model(&s, "forgot").await;
    assert_eq!(done["state"], "failed", "{done}");
    assert_eq!(done["errorCode"], "NoGatedAccess", "{done}");
    assert_eq!(done["errorSettings"], "accounts", "{done}");
    assert!(done.get("errorUrl").is_none(), "{done}");
    let e = done["error"].as_str().unwrap();
    assert!(
        e.starts_with("Your Hugging Face token cannot download gated models."),
        "{e}"
    );
}

/// A keychain that can be read but refuses to store.
struct ReadOnly(Arc<ovs_core::secrets::MemorySecrets>);
impl ovs_core::secrets::Secrets for ReadOnly {
    fn get(&self, a: &str) -> Option<String> {
        self.0.get(a)
    }
    fn set(&self, _: &str, _: &str) -> std::io::Result<()> {
        Err(std::io::Error::other("keychain is locked"))
    }
    fn delete(&self, a: &str) -> std::io::Result<()> {
        self.0.delete(a)
    }
    fn hf_kept(&self) -> Option<&ovs_core::secrets::HfKept> {
        self.0.hf_kept()
    }
}

/// Hugging Face with a token endpoint that refuses every refresh token.
struct RefusesRenewal(Arc<Account>);
impl ovs_core::agent_install::Fetch for RefusesRenewal {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        self.0.get(url)
    }
    fn get_bearer(&self, url: &str, token: &str) -> std::io::Result<Vec<u8>> {
        self.0.get_bearer(url, token)
    }
    fn head_bearer(&self, url: &str, token: &str) -> std::io::Result<u16> {
        self.0.head_bearer(url, token)
    }
    fn post_form(&self, _: &str, _: &[(&str, &str)]) -> std::io::Result<Vec<u8>> {
        Err(std::io::Error::other("400 Bad Request: invalid_grant"))
    }
}

/// A sign-in that has run out, whose refused refresh token cannot be dropped (the keychain refuses to store).
fn expired_sign_in(s: &Setup) {
    let mut c = ovs_core::secrets::HfCredential::pasted("hf_old_token");
    c.via = ovs_core::secrets::HfVia::SignIn;
    c.expires_at = Some(1);
    c.refresh_token = Some("refresh".into());
    ovs_core::secrets::write_hf(&*s.secrets, &c).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renewal_the_keychain_blocks_answers_500_keychain_and_downloads_nothing() {
    let rec = recipes();
    let dir = rec.path().to_path_buf();
    let s = setup_store(rec, dir, Arc::new(RefusesRenewal(account_hub(true))), true).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    expired_sign_in(&s);
    add_recipe(
        &s,
        "marked",
        json!([{"repo": "facebook/sam3", "gated": true}]),
    );
    let r = s.core.api("POST", "/api/models/marked/install", None).await;
    let e = &r.json()["error"];
    assert_eq!((r.status, e["code"].as_str()), (500, Some("Keychain")));
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains(ovs_core::secrets::keeper()),
        "{e}"
    );
    assert!(envs_of(&s, "fetch").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_renewal_the_keychain_blocks_fails_the_job_with_errorcode_keychain() {
    let rec = recipes();
    let dir = rec.path().to_path_buf();
    let s = setup_store(rec, dir, Arc::new(RefusesRenewal(refusing_hub())), true).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    expired_sign_in(&s);
    add_recipe(&s, "forgot", json!([{"repo": "refuse-401/gated"}]));
    let done = install_model(&s, "forgot").await;
    assert_eq!(done["state"], "failed", "{done}");
    assert_eq!(done["errorCode"], "Keychain", "{done}");
    assert!(envs_of(&s, "fetch").is_empty());
}

// --- a standard diffusers repository installs as a generated family, tried once (stage 2b, Task 5) -------------

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// A small standard diffusers repository `repo` (image: a Flux pipeline; video: a Wan one), with a repository of its
/// GGUFs (`<repo>-gguf`: Q8_0 and Q4_K_M) found as its quantized versions: what Hugging Face answers about both. A
/// repository of the org `gated` is gated.
fn standard_answers(repo: &'static str, video: bool) -> Vec<(&'static str, Option<Value>)> {
    let (class, tag, te, tr, vae) = if video {
        (
            "WanPipeline",
            "text-to-video",
            "UMT5EncoderModel",
            "WanTransformer3DModel",
            "AutoencoderKLWan",
        )
    } else {
        (
            "FluxPipeline",
            "text-to-image",
            "CLIPTextModel",
            "FluxTransformer2DModel",
            "AutoencoderKL",
        )
    };
    let index = json!({
        "_class_name": class,
        "_diffusers_version": "0.43.0",
        "scheduler": ["diffusers", "FlowMatchEulerDiscreteScheduler"],
        "text_encoder": ["transformers", te],
        "tokenizer": ["transformers", "AutoTokenizer"],
        "transformer": ["diffusers", tr],
        "vae": ["diffusers", vae]
    });
    let files: &[(&str, u64)] = &[
        ("README.md", 2_000),
        ("model_index.json", 500),
        ("scheduler/scheduler_config.json", 300),
        ("text_encoder/config.json", 600),
        ("text_encoder/model.safetensors", 2_000_000_000),
        ("tokenizer/tokenizer_config.json", 700),
        ("tokenizer/vocab.json", 1_000_000),
        ("transformer/config.json", 400),
        (
            "transformer/diffusion_pytorch_model.safetensors",
            8_000_000_000,
        ),
        ("vae/config.json", 800),
        ("vae/diffusion_pytorch_model.safetensors", 160_000_000),
    ];
    let siblings = |files: &[(&str, u64)]| -> Vec<Value> {
        files
            .iter()
            .map(|(f, s)| json!({"rfilename": f, "size": s}))
            .collect()
    };
    let gguf_id = leak(format!("{repo}-gguf"));
    let gguf = json!({"id": gguf_id, "sha": sha_of(gguf_id), "pipeline_tag": tag, "library_name": "gguf",
        "gated": false, "downloads": 500, "tags": ["gguf"], "cardData": {"license": "apache-2.0", "base_model": [repo]},
        "siblings": siblings(&[("README.md", 1_000), ("model-Q8_0.gguf", 4_400_000_000), ("model-Q4_K_M.gguf", 2_400_000_000)])});
    let main = json!({"id": repo, "sha": sha_of(repo), "pipeline_tag": tag, "library_name": "diffusers",
        "gated": if repo.starts_with("gated/") { json!("auto") } else { json!(false) }, "downloads": 1000, "tags": ["diffusers"], "cardData": {"license": "apache-2.0"},
        "siblings": siblings(files)});
    let (org, name) = repo.split_once('/').unwrap();
    vec![
        (
            leak(format!("resolve/{}/model_index.json", sha_of(repo))),
            Some(index),
        ),
        (
            leak(format!("filter=base_model%3Aquantized%3A{org}%2F{name}")),
            Some(json!([gguf.clone()])),
        ),
        (leak(format!("api/models/{gguf_id}")), Some(gguf)),
        (leak(format!("api/models/{repo}")), Some(main)),
    ]
}

/// A hub knowing the standard repositories the tests install.
fn standard_hub() -> FakeHub {
    let mut answers = Vec::new();
    for (repo, video) in [
        ("tiny/flux", false),
        ("tiny/wan", true),
        ("fail-trial/flux", false),
        ("slow-trial/flux", false),
        ("old/flux", false),
        ("gated/flux", false),
    ] {
        answers.extend(standard_answers(repo, video));
    }
    // A text-to-image diffusers repository OVS cannot wire itself (its weights only in fp16 copies).
    answers.push((
        "api/models/odd/fp16-only",
        Some(json!({"id": "odd/fp16-only", "sha": sha_of("odd/fp16-only"), "pipeline_tag": "text-to-image",
            "library_name": "diffusers", "gated": false, "downloads": 10, "cardData": {"license": "mit"},
            "siblings": [
                {"rfilename": "model_index.json", "size": 400},
                {"rfilename": "unet/config.json", "size": 400},
                {"rfilename": "unet/diffusion_pytorch_model.fp16.safetensors", "size": 1_700_000_000u64}
            ]})),
    ));
    answers.push((
        leak(format!(
            "resolve/{}/model_index.json",
            sha_of("odd/fp16-only")
        )),
        Some(json!({"_class_name": "StableDiffusionXLPipeline", "unet": ["diffusers", "UNet2DConditionModel"]})),
    ));
    FakeHub(answers)
}

async fn standard_setup() -> Setup {
    let s = setup_with(Arc::new(standard_hub())).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    s
}

/// Asks to install `body` (a human at the keyboard unless it names an actor) and waits for the job.
async fn hf_install_job(s: &Setup, mut body: Value) -> Value {
    if body.get("actor").is_none() {
        body["actor"] = human();
    }
    let r = s
        .core
        .api("POST", "/api/models/hf/install", Some(body))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    job_done(&s.core, r.json()["id"].as_str().unwrap()).await
}

fn marker_of(s: &Setup, id: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(s.models.paths.marker(id)).unwrap()).unwrap()
}

/// The engine's `run` lines, in order.
fn engine_runs(s: &Setup) -> Vec<Value> {
    s.engine
        .calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, a, _)| a.last().map(String::as_str) == Some("engine"))
        .map(|(_, _, line)| serde_json::from_str::<Value>(line).unwrap())
        .filter(|v| v["op"] == "run")
        .collect()
}

async fn installed_card(s: &Setup, id: &str) -> Value {
    let r = s
        .core
        .api("GET", "/api/models/store?source=installed", None)
        .await
        .json();
    r["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("no card {id} in {r}"))
        .clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn installing_a_standard_repo_makes_its_family_and_tries_it() {
    let s = standard_setup().await;
    let best = s
        .core
        .get(&format!("/api/models/hf/inspect?repo={}", enc("tiny/flux")))
        .await
        .json()["best"]
        .as_str()
        .unwrap()
        .to_string();
    let done = hf_install_job(&s, json!({"repo": "tiny/flux"})).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["result"]["installed"], true, "{done}");
    assert_eq!(done["result"]["trial"], "ok", "{done}");
    let id = "hf--tiny--flux";
    let home = &s.models.paths;
    let fam = home.home_families().join(id);
    assert!(fam.join("family.json").is_file());
    assert!(
        std::fs::read_to_string(fam.join("family.py"))
            .unwrap()
            .contains("generic.family(\"diffusers:FluxPipeline\", \"image\")")
    );
    let recipe = s.models.recipe(id).expect("its recipe is kept");
    assert_eq!(recipe.family.as_deref(), Some(id));
    assert!(
        home.generated_recipes()
            .join(id)
            .join("recipe.json")
            .is_file()
    );
    assert!(s.models.installed(id));
    let marker = marker_of(&s, id);
    assert_eq!(marker["variants"]["transformer"], json!([best]), "{marker}");
    assert_eq!(marker["trial"], "ok");
    // No runner: the old smoke test is not what tried it.
    assert!(
        !s.engine
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|(_, a, _)| a.contains(&"smoke".to_string()))
    );
    // One small run in the engine, of the family just written.
    let runs = engine_runs(&s);
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(runs[0]["family"], fam.to_string_lossy().as_ref());
    assert_eq!(
        runs[0]["inputs"],
        json!({"prompt": "a red circle on a white background", "width": 256, "height": 256, "steps": 2})
    );
    let card = installed_card(&s, id).await;
    assert!(card["trialError"].is_null(), "{card}");
    assert_eq!(card["verdict"]["status"], "ready", "{card}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chosen_version_is_installed() {
    let s = standard_setup().await;
    // A version the repository does not have is refused, naming those it has.
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "tiny/flux", "version": "q6", "actor": human()})),
        )
        .await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (400, Some("Invalid")),
        "{}",
        r.text()
    );
    let msg = r.json()["error"]["message"].as_str().unwrap().to_string();
    assert!(msg.contains("bf16, fp8, q8, q4"), "{msg}");
    assert!(engine_runs(&s).is_empty());

    let done = hf_install_job(&s, json!({"repo": "tiny/flux", "version": "q8"})).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["result"]["trial"], "ok", "{done}");
    let id = "hf--tiny--flux";
    assert_eq!(marker_of(&s, id)["variants"]["transformer"], json!(["q8"]));
    // The GGUF file was downloaded, not the transformer's own weights.
    let calls = s.engine.calls.lock().unwrap().clone();
    let fetch: Value = serde_json::from_str(
        &calls
            .iter()
            .find(|(_, a, _)| a.contains(&"fetch".to_string()))
            .expect("a fetch")
            .2,
    )
    .unwrap();
    let allow = allowed(&fetch);
    assert!(allow.contains(&"model-Q8_0.gguf".to_string()), "{allow:?}");
    assert!(
        !allow
            .iter()
            .any(|a| a.starts_with("transformer/") && a.ends_with(".safetensors")),
        "{allow:?}"
    );
    // The trial ran the version installed.
    assert_eq!(engine_runs(&s)[0]["pick"]["transformer"]["variant"], "q8");
    // The inspection now says which version is here.
    let v = s
        .core
        .get(&format!("/api/models/hf/inspect?repo={}", enc("tiny/flux")))
        .await
        .json();
    let status = |id: &str| -> String {
        v["versions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == id)
            .unwrap()["verdict"]["status"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(status("q8"), "ready", "{v}");
    for other in ["bf16", "fp8", "q4"] {
        assert_ne!(status(other), "ready", "{other}: {v}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_video_family_is_tried_with_a_few_frames() {
    let s = standard_setup().await;
    let done = hf_install_job(&s, json!({"repo": "tiny/wan"})).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["result"]["trial"], "ok", "{done}");
    assert_eq!(
        engine_runs(&s)[0]["inputs"],
        json!({"prompt": "a red circle on a white background", "width": 256, "height": 256, "steps": 2, "frames": 9})
    );
    assert_eq!(marker_of(&s, "hf--tiny--wan")["trial"], "ok");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_trial_keeps_the_install_and_says_so() {
    let s = standard_setup().await;
    let done = hf_install_job(&s, json!({"repo": "fail-trial/flux"})).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["result"]["installed"], true, "{done}");
    let trial = done["result"]["trial"].as_str().unwrap();
    assert!(trial.starts_with("failed: "), "{done}");
    assert!(trial.contains("no kernel image"), "{done}");
    let id = "hf--fail-trial--flux";
    assert!(s.models.installed(id));
    assert!(
        s.models
            .paths
            .home_families()
            .join(id)
            .join("family.json")
            .is_file()
    );
    assert_eq!(marker_of(&s, id)["trial"], trial);
    let card = installed_card(&s, id).await;
    assert!(
        card["trialError"]
            .as_str()
            .unwrap_or_default()
            .contains("no kernel image"),
        "{card}"
    );
    assert!(card["smokeError"].is_null(), "{card}");
}

/// Cancelling during the trial of a generated family keeps the install: the family is there, its trial was skipped.
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_family_trial_keeps_the_install() {
    let s = standard_setup().await;
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "slow-trial/flux", "actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let job = r.json()["id"].as_str().unwrap().to_string();
    // The run reached the engine (up to 30 s on a loaded machine).
    for _ in 0..3000 {
        if !engine_runs(&s).is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(engine_runs(&s).len(), 1);
    s.core
        .api("POST", &format!("/api/jobs/{job}/cancel"), Some(json!({})))
        .await;
    let j = job_done(&s.core, &job).await;
    assert_eq!(
        (
            j["result"]["installed"].as_bool(),
            j["result"]["trial"].as_str(),
            j["log"].as_array().unwrap().last().unwrap().as_str()
        ),
        (
            Some(true),
            Some("skipped"),
            Some("The trial was stopped; the model is installed.")
        ),
        "{j}"
    );
    let id = "hf--slow-trial--flux";
    assert!(s.models.installed(id));
    assert!(s.models.recipe(id).is_some());
    assert_eq!(marker_of(&s, id)["trial"], "skipped");
}

/// A model installed through the old text-to-image runner keeps its recipe and still generates; installing its
/// repository again (now a standard one OVS makes a family of) changes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn old_runner_installs_still_run() {
    let s = standard_setup().await;
    let id = "hf--old--flux";
    let dir = s.models.paths.generated_recipes().join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let recipe = json!({
        "id": id, "name": "flux", "kind": "image", "capabilities": ["text-to-image"],
        "summary": "From Hugging Face: old/flux", "license": "apache-2.0", "commercial": true, "reviewed": false,
        "vramGb": 12.0, "diskGb": 10.0,
        "platforms": {"windows-nvidia": "works", "linux-nvidia": "works"},
        "python": {"packages": ["diffusers>=0.43"], "torch": true},
        "files": [{"repo": "old/flux", "allow": ["model_index.json"], "revision": sha_of("old/flux")}],
        "inputs": [{"id": "prompt", "type": "text", "label": "Prompt", "required": true}],
        "output": "image", "runner": "diffusers-text-to-image", "repo": "old/flux",
        "revision": sha_of("old/flux"), "source": "huggingface"
    })
    .to_string();
    std::fs::write(dir.join("recipe.json"), &recipe).unwrap();
    let marker = s.models.paths.marker(id);
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    std::fs::write(&marker, json!({"id": id, "smoke": "ok"}).to_string()).unwrap();
    let py = s.models.paths.python();
    std::fs::create_dir_all(py.parent().unwrap()).unwrap();
    std::fs::write(&py, "").unwrap();
    assert!(s.models.installed(id));

    let r = s
        .core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": id, "inputs": {"prompt": "a cat"}, "actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    let calls = s.engine.calls.lock().unwrap().clone();
    let generate = calls
        .iter()
        .find(|(_, a, _)| a.contains(&"generate".to_string()))
        .expect("the runner's generate");
    assert!(generate.2.contains("\"diffusers-text-to-image\""));

    for actor in [human(), agent()] {
        let r = s
            .core
            .api(
                "POST",
                "/api/models/hf/install",
                Some(json!({"repo": "old/flux", "actor": actor})),
            )
            .await;
        assert_eq!(
            (r.status, r.json()["error"]["code"].as_str()),
            (409, Some("AlreadyInstalled")),
            "{}",
            r.text()
        );
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("recipe.json")).unwrap(),
        recipe
    );
    assert!(!s.models.paths.home_families().join(id).exists());
}

/// A text-to-image repository OVS cannot make a family of is not installed through the old runner any more: the
/// agent wires it.
#[tokio::test(flavor = "multi_thread")]
async fn a_repo_ovs_cannot_wire_needs_the_agent() {
    let s = standard_setup().await;
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "odd/fp16-only", "actor": human()})),
        )
        .await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("NeedsAgent")),
        "{}",
        r.text()
    );
    // Why, as a code the studio says in the user's language.
    assert_eq!(
        r.json()["error"]["whyCode"],
        "componentWeights",
        "{}",
        r.text()
    );
    assert!(
        r.json()["error"]["whyParams"]["name"].is_string(),
        "{}",
        r.text()
    );
    assert!(s.models.recipe("hf--odd--fp16-only").is_none());
}

/// An agent asks the user before a family is installed, as for any model OVS has not verified.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_asks_the_user_before_a_family_install() {
    let s = standard_setup().await;
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "tiny/flux", "actor": agent()})),
        )
        .await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("NeedsApproval")),
        "{}",
        r.text()
    );
    let a = s.core.get("/api/models/approvals").await.json();
    let list = a["approvals"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{a}");
    assert_eq!(list[0]["repo"], "tiny/flux");
    assert_eq!(list[0]["revision"], sha_of("tiny/flux"));
    // The user's yes installs it as a family, tried once.
    let r = s
        .core
        .api(
            "POST",
            &format!("/api/models/approvals/{}", list[0]["id"].as_str().unwrap()),
            Some(json!({"approve": true})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["result"]["trial"], "ok", "{done}");
    assert!(s.models.recipe("hf--tiny--flux").unwrap().family.is_some());
}

/// What an agent asks for, version included, is what the user's yes installs; a newer request for the same repository
/// replaces the earlier one.
#[tokio::test(flavor = "multi_thread")]
async fn an_agents_chosen_version_is_what_the_user_approves() {
    let s = standard_setup().await;
    for version in ["q4", "q8"] {
        let r = s
            .core
            .api(
                "POST",
                "/api/models/hf/install",
                Some(json!({"repo": "tiny/flux", "version": version, "actor": agent()})),
            )
            .await;
        assert_eq!(
            (r.status, r.json()["error"]["code"].as_str()),
            (409, Some("NeedsApproval")),
            "{}",
            r.text()
        );
    }
    let a = s.core.get("/api/models/approvals").await.json();
    let list = a["approvals"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{a}");
    assert_eq!(list[0]["version"], "q8", "{a}");
    let r = s
        .core
        .api(
            "POST",
            &format!("/api/models/approvals/{}", list[0]["id"].as_str().unwrap()),
            Some(json!({"approve": true})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(
        marker_of(&s, "hf--tiny--flux")["variants"]["transformer"],
        json!(["q8"])
    );
}

/// The family's files cannot be saved: a first install leaves nothing installed, a reinstall of one that works keeps
/// it installed.
#[tokio::test(flavor = "multi_thread")]
async fn a_family_that_cannot_be_saved_keeps_an_earlier_install() {
    let s = standard_setup().await;
    let id = "hf--tiny--flux";
    // A folder where family.py goes: writing it fails.
    let blocker = s.models.paths.home_families().join(id).join("family.py");
    std::fs::create_dir_all(&blocker).unwrap();
    let done = hf_install_job(&s, json!({"repo": "tiny/flux"})).await;
    assert_eq!(done["state"], "failed", "{done}");
    assert!(!s.models.paths.marker(id).exists());
    std::fs::remove_dir_all(&blocker).unwrap();
    let done = hf_install_job(&s, json!({"repo": "tiny/flux"})).await;
    assert_eq!(done["state"], "done", "{done}");
    std::fs::remove_file(&blocker).unwrap();
    std::fs::create_dir_all(&blocker).unwrap();
    let done = hf_install_job(&s, json!({"repo": "tiny/flux", "version": "q8"})).await;
    assert_eq!(done["state"], "failed", "{done}");
    assert!(s.models.installed(id));
}

/// The trial runs the version this install put in, not another one installed earlier.
#[tokio::test(flavor = "multi_thread")]
async fn the_trial_runs_the_version_just_installed() {
    let s = standard_setup().await;
    for version in ["q8", "fp8"] {
        let done = hf_install_job(&s, json!({"repo": "tiny/flux", "version": version})).await;
        assert_eq!(done["result"]["trial"], "ok", "{done}");
    }
    let runs = engine_runs(&s);
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(runs[0]["pick"]["transformer"]["variant"], "q8");
    assert_eq!(runs[1]["pick"]["transformer"]["variant"], "fp8");
}

/// A gated standard repository: refused with what to do while no account is connected; once connected, it installs
/// as a family and only the download step is handed the token.
#[tokio::test(flavor = "multi_thread")]
async fn a_gated_standard_repo_installs_as_a_family_once_connected() {
    let hub = Arc::new(Account {
        inner: standard_hub(),
        terms_accepted: true,
        revoked: false,
        tokens: Mutex::new(Vec::new()),
        probed: Mutex::new(Vec::new()),
    });
    let s = setup_with(hub.clone()).await;
    s.models
        .set_system_for_tests(Some(system(32.0, 64.0, 300.0)));
    let ask = || {
        s.core.api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "gated/flux", "actor": human()})),
        )
    };
    let r = ask().await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("NeedsAccount")),
        "{}",
        r.text()
    );
    assert!(envs_of(&s, "fetch").is_empty());
    connect(&s);
    let r = ask().await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["result"]["trial"], "ok", "{done}");
    assert!(
        hub.tokens
            .lock()
            .unwrap()
            .iter()
            .all(|t| t == "hf_test_token")
    );
    let fetches = envs_of(&s, "fetch");
    assert_eq!(fetches.len(), 1);
    assert_eq!(fetches[0].get("HF_TOKEN"), Some("hf_test_token"));
    // Every other step, the engine's trial included, goes without it.
    let all = s.engine.envs.lock().unwrap().clone();
    let others: Vec<_> = all
        .iter()
        .filter(|(a, _, _)| !a.iter().any(|x| x == "fetch"))
        .collect();
    assert!(
        others
            .iter()
            .any(|(a, _, _)| a.last().map(String::as_str) == Some("engine"))
    );
    for (a, env, _) in others {
        assert!(!env.iter().any(|(k, _)| k == "HF_TOKEN"), "{a:?}");
    }
    let recipe = s.models.recipe("hf--gated--flux").unwrap();
    assert!(recipe.files.iter().all(|f| f.gated), "{:?}", recipe.files);
}

/// An installed family takes another version when one not installed yet is asked for: it is fetched and tried, and
/// the install keeps both. Asking for an installed version, or for none, changes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn another_version_of_an_installed_family_installs_and_is_tried() {
    let s = standard_setup().await;
    let id = "hf--fail-trial--flux";
    let done = hf_install_job(&s, json!({"repo": "fail-trial/flux", "version": "q8"})).await;
    assert!(
        done["result"]["trial"]
            .as_str()
            .unwrap()
            .starts_with("failed: "),
        "{done}"
    );
    let done = hf_install_job(&s, json!({"repo": "fail-trial/flux", "version": "fp8"})).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["result"]["trial"], "ok", "{done}");
    assert_eq!(
        marker_of(&s, id)["variants"]["transformer"],
        json!(["q8", "fp8"])
    );
    let runs = engine_runs(&s);
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(runs[1]["pick"]["transformer"]["variant"], "fp8");
    // Installed now (bf16 has the same files as fp8), or none asked for: already installed, for people and agents.
    for (version, actor) in [
        (json!("q8"), human()),
        (json!("bf16"), human()),
        (Value::Null, human()),
        (json!("fp8"), agent()),
        (Value::Null, agent()),
    ] {
        let mut body = json!({"repo": "fail-trial/flux", "actor": actor});
        if !version.is_null() {
            body["version"] = version.clone();
        }
        let r = s
            .core
            .api("POST", "/api/models/hf/install", Some(body))
            .await;
        assert_eq!(
            (r.status, r.json()["error"]["code"].as_str()),
            (409, Some("AlreadyInstalled")),
            "{version}: {}",
            r.text()
        );
    }
    // A version not installed yet: an agent asks the user for that one.
    let r = s
        .core
        .api(
            "POST",
            "/api/models/hf/install",
            Some(json!({"repo": "fail-trial/flux", "version": "q4", "actor": agent()})),
        )
        .await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("NeedsApproval")),
        "{}",
        r.text()
    );
    let a = s.core.get("/api/models/approvals").await.json();
    assert_eq!(a["approvals"][0]["version"], "q4", "{a}");
    assert_eq!(engine_runs(&s).len(), 2);
}

/// Another version of an installed family is refused once the repository moved on since the install (409 RepoMoved):
/// the family would be rewritten at the new commit while the versions installed were fetched at the old one. Nothing
/// installs and the installed family is untouched; removing and installing again updates it.
#[tokio::test(flavor = "multi_thread")]
async fn another_version_after_the_repo_moved_is_refused() {
    let s = standard_setup().await;
    let id = "hf--tiny--flux";
    let done = hf_install_job(&s, json!({"repo": "tiny/flux", "version": "q8"})).await;
    assert_eq!(done["state"], "done", "{done}");
    // Installed at an older commit than the one Hugging Face has now.
    let old = "1111111111111111111111111111111111111111";
    let at = s
        .models
        .paths
        .generated_recipes()
        .join(id)
        .join("recipe.json");
    let mut r: Value = serde_json::from_str(&std::fs::read_to_string(&at).unwrap()).unwrap();
    r["revision"] = json!(old);
    std::fs::write(&at, r.to_string()).unwrap();
    let family = s.models.paths.home_families().join(id).join("family.json");
    let before = std::fs::read_to_string(&family).unwrap();
    let runs = engine_runs(&s).len();
    for actor in [human(), agent()] {
        let r = s
            .core
            .api(
                "POST",
                "/api/models/hf/install",
                Some(json!({"repo": "tiny/flux", "version": "fp8", "actor": actor})),
            )
            .await;
        assert_eq!(
            (r.status, r.json()["error"]["code"].as_str()),
            (409, Some("RepoMoved")),
            "{}",
            r.text()
        );
        assert!(r.text().contains("remove"), "{}", r.text());
    }
    assert_eq!(std::fs::read_to_string(&family).unwrap(), before);
    assert_eq!(marker_of(&s, id)["variants"]["transformer"], json!(["q8"]));
    assert_eq!(engine_runs(&s).len(), runs);
    assert_eq!(
        s.core.get("/api/models/approvals").await.json()["approvals"],
        json!([])
    );
}

/// I2: one licence label everywhere. The core sends `label` (from the one table, `crate::licence`) on store cards, for
/// recipes and for Hugging Face repositories, and on the models list, so the studio never works one out on its own: a
/// recipe that says not commercial under a licence OVS cannot read is "check" on every screen, as in the render notes,
/// and FLUX.1-dev's licence name reads non-commercial on its Hub card.
#[tokio::test(flavor = "multi_thread")]
async fn one_licence_label_everywhere() {
    let mut flux = hf_repo(
        "black-forest-labs/FLUX.1-dev",
        "mask-generation",
        "transformers",
        json!(false),
        "other",
        &[("config.json", 600), ("model.safetensors", 100_000_000)],
    );
    flux["cardData"]["license_name"] = json!("flux-1-dev-non-commercial-license");
    let s = setup_with(Arc::new(FakeHub(vec![
        (
            "api/models/black-forest-labs/FLUX.1-dev",
            Some(flux.clone()),
        ),
        ("search=flux", Some(json!([flux]))),
    ])))
    .await;
    for (id, license, commercial) in [
        ("unclear-test", "other", false),
        ("nc-test", "cc-by-nc-4.0", false),
        ("credit-test", "cc-by-4.0", true),
    ] {
        let dir = s.recipes.path().join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("recipe.json"),
            json!({"id": id, "name": id, "kind": "image", "license": license, "commercial": commercial,
                "reviewed": true, "vramGb": 1, "diskGb": 1, "python": {"torch": true}, "inputs": [], "output": "image"})
            .to_string(),
        )
        .unwrap();
    }
    let want = [
        ("unclear-test", json!({"use": "check", "credit": false})),
        ("nc-test", json!({"use": "nonCommercial", "credit": true})),
        ("credit-test", json!({"use": "commercial", "credit": true})),
    ];
    let store = s
        .core
        .api("GET", "/api/models/store?source=verified", None)
        .await
        .json();
    let list = s.core.api("GET", "/api/models", None).await.json();
    for (id, label) in &want {
        let card = store["cards"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == *id)
            .unwrap_or_else(|| panic!("{id} on the store"));
        assert_eq!(card["label"], *label, "store card {id}");
        let m = list["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == *id)
            .unwrap_or_else(|| panic!("{id} in the list"));
        assert_eq!(m["label"], *label, "models list {id}");
    }
    let hf = s
        .core
        .api("GET", "/api/models/store?source=hf&q=flux", None)
        .await
        .json();
    let card = hf["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["repo"] == "black-forest-labs/FLUX.1-dev")
        .unwrap_or_else(|| panic!("{hf}"));
    assert_eq!(
        card["label"],
        json!({"use": "nonCommercial", "credit": false}),
        "{card}"
    );
}

/// Answers every Hugging Face search with nothing and keeps the URLs it was asked for.
struct Searches(Mutex<Vec<String>>);
impl ovs_core::agent_install::Fetch for Searches {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        self.0.lock().unwrap().push(url.to_string());
        Ok(b"[]".to_vec())
    }
}

/// Final review M4: the pose runners run only OVS's own recipes, so a pose search does not pull Hugging Face's
/// keypoint-detection models (none could run), and "자세히" (in detail) in a Korean query is not a pose search.
#[tokio::test(flavor = "multi_thread")]
async fn pose_searches_ask_hugging_face_for_no_keypoint_models() {
    let fetch = Arc::new(Searches(Mutex::new(Vec::new())));
    let s = setup_with(fetch.clone()).await;
    for q in [
        "capability=pose",
        "capability=pose-whole-body",
        "q=pose",
        "q=%EC%9E%90%EC%84%B8%ED%9E%88",
    ] {
        let r = s
            .core
            .api("GET", &format!("/api/models/store?{q}"), None)
            .await;
        assert_eq!(r.status, 200, "{q}: {}", r.text());
    }
    let urls = fetch.0.lock().unwrap().clone();
    assert!(!urls.iter().any(|u| u.contains("keypoint")), "{urls:#?}");
}
/// A picture made while another project became the open one waits in its own project, and lands there when that
/// project is opened again: never in the other one, and never lost.
#[tokio::test(flavor = "multi_thread")]
async fn a_result_made_while_another_project_is_open_lands_in_its_own_project_later() {
    let s = family_setup().await;
    s.models
        .set_system_for_tests(Some(system(24.0, 64.0, 300.0)));
    install_family(&s, "z-image-turbo").await;
    let first = s.core.tmp.path().join("proj");
    let r = s
        .core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "z-image-turbo", "inputs": {"prompt": "wait for go"}, "actor": agent()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    let out = first.join("generated").join(&id);
    // The run has started (its folder is there): another project becomes the open one.
    for _ in 0..1500 {
        if out.is_dir()
            && s.engine
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|(_, _, l)| l.contains("wait for go"))
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let other = s.core.tmp.path().join("other");
    let c = s
        .core
        .api(
            "POST",
            "/api/project/create",
            Some(json!({"dir": other.to_string_lossy(), "name": "Other"})),
        )
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    std::fs::write(out.join("go"), "").unwrap();
    let done = job_done(&s.core, &id).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["result"]["waitingForName"], "P", "{done}");
    // Nothing came into the open project.
    let open = s.core.api("GET", "/api/project", None).await.json();
    let generated = |p: &Value| {
        p["project"]["assets"]
            .as_object()
            .unwrap()
            .values()
            .filter(|a| {
                a["path"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("generated/")
            })
            .count()
    };
    assert_eq!(generated(&open), 0, "{open}");
    // Its own project opened again: the picture is there, once.
    let o = s
        .core
        .api(
            "POST",
            "/api/project/open",
            Some(json!({"dir": first.to_string_lossy()})),
        )
        .await;
    assert_eq!(o.status, 200, "{}", o.text());
    let mut back = Value::Null;
    for _ in 0..1500 {
        back = s.core.api("GET", "/api/project", None).await.json();
        if generated(&back) > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(generated(&back), 1, "{back}");
    let a = back["project"]["assets"]
        .as_object()
        .unwrap()
        .values()
        .find(|a| {
            a["path"]
                .as_str()
                .unwrap_or_default()
                .starts_with("generated/")
        })
        .unwrap()
        .clone();
    assert_eq!(a["path"], format!("generated/{id}/image.png"), "{a}");
    assert_eq!(a["meta"]["recipe"]["model"], "z-image-turbo", "{a}");
    // Opening it once more lands nothing twice.
    s.core
        .api(
            "POST",
            "/api/project/open",
            Some(json!({"dir": first.to_string_lossy()})),
        )
        .await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let again = s.core.api("GET", "/api/project", None).await.json();
    assert_eq!(generated(&again), 1, "{again}");
}

/// A category no runner covers (Video, Sound, Voice, Music, Speech to text, Upscale) lists Hugging Face's models for
/// its task even with nothing typed, most downloaded first; frame interpolation has no task, so it still waits for
/// words. Video listed only what was installed (the user, 2026-12-14).
#[tokio::test(flavor = "multi_thread")]
async fn a_category_without_a_runner_lists_its_hugging_face_models_without_a_query() {
    let fetch = Arc::new(Searches(Mutex::new(Vec::new())));
    let s = setup_with(fetch.clone()).await;
    for (cap, tag) in [
        ("text-to-video", Some("text-to-video")),
        ("text-to-audio", Some("text-to-audio")),
        ("text-to-speech", Some("text-to-speech")),
        ("music", Some("text-to-audio")),
        ("upscale", Some("image-to-image")),
        ("interpolate", None),
    ] {
        fetch.0.lock().unwrap().clear();
        let r = s
            .core
            .api("GET", &format!("/api/models/store?capability={cap}"), None)
            .await;
        assert_eq!(r.status, 200, "{cap}: {}", r.text());
        let urls = fetch.0.lock().unwrap().clone();
        match tag {
            Some(t) => assert!(
                urls.iter()
                    .any(|u| u.contains("sort=downloads") && u.contains(&format!("filter={t}"))),
                "{cap}: {urls:#?}"
            ),
            None => assert!(
                urls.iter().all(|u| !u.contains("sort=downloads")),
                "{cap}: {urls:#?}"
            ),
        }
    }
}

/// Hugging Face answers as many models as asked for: `org/m0`, `org/m1`, ... (text-to-audio), and each one's details.
struct ManyHub;
impl ovs_core::agent_install::Fetch for ManyHub {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        let model = |id: &str| {
            json!({"id": id, "sha": "abc", "pipeline_tag": "text-to-audio", "library_name": "transformers",
                   "gated": false, "downloads": 10, "likes": 1, "cardData": {"license": "mit"},
                   "siblings": [{"rfilename": "config.json"}]})
        };
        if url.contains("sort=downloads") {
            let limit: usize = url
                .split("limit=")
                .nth(1)
                .and_then(|r| r.split('&').next())
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            let list: Vec<Value> = (0..limit).map(|i| model(&format!("org/m{i}"))).collect();
            return Ok(serde_json::to_vec(&list).unwrap());
        }
        let id = url
            .split("/api/models/")
            .nth(1)
            .unwrap_or("")
            .split('?')
            .next()
            .unwrap_or("");
        Ok(serde_json::to_vec(&model(id)).unwrap())
    }
}

/// The library shows Hugging Face a page at a time and says when there is more (hfMore); the next page (page=1) brings
/// only the models after the first page's, not the installed and verified ones again.
#[tokio::test(flavor = "multi_thread")]
async fn more_hugging_face_models_come_a_page_at_a_time() {
    let s = setup_with(Arc::new(ManyHub)).await;
    let ids = |r: &Value| -> Vec<String> {
        r["cards"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap().to_string())
            .collect()
    };
    let first = s.core.get("/api/models/store?source=hf").await.json();
    assert_eq!(first["hfMore"], true, "{first}");
    let a = ids(&first);
    assert!(a.len() >= 20, "{a:?}");
    let second = s
        .core
        .get("/api/models/store?source=hf&page=1")
        .await
        .json();
    assert_eq!(second["hfMore"], true);
    let b = ids(&second);
    assert_eq!(b.len(), a.len(), "{b:?}");
    assert!(b.iter().all(|id| !a.contains(id)), "{a:?} {b:?}");
    // A category's next page has no installed or verified cards either.
    let all = s
        .core
        .get("/api/models/store?page=1&q=whisper")
        .await
        .json();
    assert!(!ids(&all).iter().any(|id| id == "whisper-test"), "{all}");
}

/// A model's file is on the disk before the project names it: when it cannot be put there, the job fails saying which
/// file and nothing is added. (A power cut left results that OVS showed as finished with only zeros in them.)
#[tokio::test(flavor = "multi_thread")]
async fn a_result_is_flushed_before_the_project_names_it() {
    let s = family_setup().await;
    s.models
        .set_system_for_tests(Some(system(24.0, 64.0, 300.0)));
    install_family(&s, "z-image-turbo").await;
    let project = s.core.tmp.path().join("proj");
    let generate = async || {
        let r = s
            .core
            .api(
                "POST",
                "/api/generate",
                Some(json!({"model": "z-image-turbo", "inputs": {"prompt": "a cat"}, "actor": agent()})),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        job_done(&s.core, r.json()["id"].as_str().unwrap()).await
    };
    let assets = async || {
        let p = s.core.api("GET", "/api/project", None).await.json();
        p["project"]["assets"].as_object().unwrap().len()
    };
    let w = ovs_disk::watch::Watch::below(&project);
    let before = assets().await;
    let done = generate().await;
    assert_eq!(done["state"], "done", "{done}");
    let made = project.join(done["result"]["files"][0].as_str().unwrap());
    assert!(w.flushed(&made), "{:?}", w.steps());
    assert_eq!(assets().await, before + 1);

    w.fail_flushes(|p| p.ends_with("image.png"));
    let done = generate().await;
    assert_eq!(done["state"], "failed", "{done}");
    assert!(
        done["error"]
            .as_str()
            .unwrap_or_default()
            .contains("image.png"),
        "{done}"
    );
    assert_eq!(assets().await, before + 1);
}

/// A generation belongs to the project it was asked in, also when another is opened while it still waits in the queue
/// (it asked for the open one only as it started, so the picture was made into the wrong project). It runs once.
#[tokio::test(flavor = "multi_thread")]
async fn a_queued_generation_is_made_in_the_project_it_was_asked_in() {
    let s = family_setup().await;
    s.models
        .set_system_for_tests(Some(system(24.0, 64.0, 300.0)));
    install_family(&s, "z-image-turbo").await;
    let first = s.core.tmp.path().join("proj");
    let held = s.core.hold_the_queue().await;
    let r = s
        .core
        .post(
            "/api/generate",
            json!({"model": "z-image-turbo", "inputs": {"prompt": "asked in the first"}, "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    let copy = s.core.open_a_copy(&first).await;
    let before = s.core.contents().await;
    held.let_go();
    let done = job_done(&s.core, &id).await;
    s.core.waits_for(&done, &first, &copy, &before).await;
    s.core.lands_in(&first, &before).await;
    let p = s.core.get("/api/project").await.json();
    let path = format!("generated/{id}/image.png");
    let assets = p["project"]["assets"].as_object().unwrap();
    assert!(assets.values().any(|a| a["path"] == path), "{p}");
    let calls = s.engine.calls.lock().unwrap();
    let runs = calls
        .iter()
        .filter(|(_, _, l)| l.contains("asked in the first"));
    assert_eq!(runs.count(), 1);
}

/// Captions belong to the clips of the project they were asked in: they wait for it, with what the file says in the
/// job's answer, and leave no folder once they are there.
#[tokio::test(flavor = "multi_thread")]
async fn queued_captions_go_on_the_clips_of_the_project_they_were_asked_in() {
    let s = setup().await;
    let job = s.core.post("/api/models/whisper-test/install", json!({}));
    job_done(&s.core, job.await.json()["id"].as_str().unwrap()).await;
    place_av(&s, 0, 0).await;
    let first = s.core.tmp.path().join("proj");
    let held = s.core.hold_the_queue().await;
    let r = s
        .core
        .post(
            "/api/generate",
            json!({"model": "whisper-test", "inputs": {"audio": "av"}, "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    let copy = s.core.open_a_copy(&first).await;
    let before = s.core.contents().await;
    held.let_go();
    let done = job_done(&s.core, &id).await;
    s.core.waits_for(&done, &first, &copy, &before).await;
    let said = done["result"]["lines"].as_array().unwrap();
    assert_eq!(said.len(), 2, "{done}");
    let now = s.core.lands_in(&first, &before).await;
    let captions = now[1].as_array().unwrap().iter();
    let captions = captions.filter(|t| t["kind"] == "caption");
    let n: usize = captions.map(|t| t["items"].as_array().unwrap().len()).sum();
    assert_eq!(n, 2, "{now}");
    let folder = first.join("generated").join(&id);
    until("no folder", || !folder.exists()).await;
}

/// The times of the words too: they go on the captions of the project they were asked in.
#[tokio::test(flavor = "multi_thread")]
async fn queued_word_times_go_on_the_captions_of_the_project_they_were_asked_in() {
    let s = setup().await;
    let job = s.core.post("/api/models/whisper-test/install", json!({}));
    job_done(&s.core, job.await.json()["id"].as_str().unwrap()).await;
    place_av(&s, 0, 0).await;
    let line = json!({"type": "caption", "id": "line", "start": 15, "duration": 75, "text": "One two three four.", "style": "default"});
    let ops = json!({"actor": human(), "ops": [
        {"op": "addTrack", "sequence": s.seq, "id": "said", "kind": "caption", "name": "C9"},
        {"op": "addItem", "sequence": s.seq, "track": "said", "item": line},
    ]});
    let r = s.core.post("/api/ops", ops).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let first = s.core.tmp.path().join("proj");
    let held = s.core.hold_the_queue().await;
    let ask = json!({"model": "whisper-test", "inputs": {"audio": "av", "language": "en"}, "wordsOf": "said", "actor": human()});
    let r = s.core.post("/api/generate", ask).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let copy = s.core.open_a_copy(&first).await;
    let before = s.core.contents().await;
    held.let_go();
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    s.core.waits_for(&done, &first, &copy, &before).await;
    let now = s.core.lands_in(&first, &before).await;
    let mut lines = now[1].as_array().unwrap().iter();
    let said = lines.find(|t| t["id"] == "said").unwrap();
    assert_eq!(said["items"].as_array().unwrap().len(), 1, "{said}");
    let words = said["items"][0]["words"].as_array().unwrap();
    assert_eq!(words.len(), 4, "{said}");
}

/// What a speech model hears is kept with the file and found again; `wordsOf: "file"` only listens; another file under
/// the same id is one nobody has listened to.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_file_says_is_searched_once_a_model_has_heard_it() {
    let s = setup().await;
    let job = s.core.post("/api/models/whisper-test/install", json!({}));
    job_done(&s.core, job.await.json()["id"].as_str().unwrap()).await;
    // A file with sound, and one without any, which nobody has to listen to.
    let mut talk = asset_json();
    talk["id"] = json!("talk");
    talk["path"] = json!("media/talk.mp4");
    talk["hasAudio"] = json!(true);
    let ops = json!({"actor": human(), "ops": [{"op": "addAsset", "asset": talk}]});
    assert_eq!(s.core.post("/api/ops", ops).await.status, 200);
    let file = s.core.tmp.path().join("proj/media/talk.mp4");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "the first file").unwrap();
    let ask = async |q: &str| {
        let path = format!("/api/media/said?q={q}");
        let r = s.core.api("GET", &path, None).await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    };
    let r = ask("three").await;
    assert_eq!(
        (&r["found"], &r["withoutWords"]),
        (&json!([]), &json!(["talk"]))
    );

    let before = s.core.contents().await;
    let body = json!({"model": "whisper-test", "inputs": {"audio": "talk", "language": "en"}, "wordsOf": "file", "actor": human()});
    let r = s.core.post("/api/generate", body).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(done["result"]["captions"], 0);
    assert_eq!(done["result"]["lines"][1]["text"], "Five six.");
    assert_eq!(s.core.contents().await, before);

    let r = ask("TWO%20three").await;
    let f = &r["found"][0];
    assert_eq!((&r["total"], &r["withoutWords"]), (&json!(1), &json!([])));
    assert_eq!((&f["asset"], &f["startSec"]), (&json!("talk"), &json!(1.0)));
    assert_eq!(
        (&f["before"], &f["found"], &f["after"]),
        (&json!("One "), &json!("two three"), &json!(" four."))
    );
    assert_eq!((&f["inSec"], &f["outSec"]), (&json!(0.25), &json!(3.35)));

    // Only who asks for the ums has the model listen for them.
    let last = || {
        let calls = s.engine.calls.lock().unwrap();
        let mut jobs = calls
            .iter()
            .filter(|(_, a, _)| a.iter().any(|x| x == "generate"));
        serde_json::from_str::<Value>(&jobs.next_back().unwrap().2).unwrap()
    };
    assert!(last()["inputs"].get("ums").is_none());
    let body = json!({"model": "whisper-test", "inputs": {"audio": "talk"}, "wordsOf": "ums", "actor": human()});
    let r = s.core.post("/api/generate", body).await;
    let done = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["result"]["captions"], 0, "{done}");
    assert_eq!(s.core.contents().await, before);
    assert_eq!(last()["inputs"]["ums"]["ko"]["words"][0], "음");

    std::fs::write(&file, "another one").unwrap();
    assert_eq!(ask("three").await["withoutWords"], json!(["talk"]));
}
