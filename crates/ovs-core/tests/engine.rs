//! The core keeps one long-lived engine (Open-VFX-Studio-dev specs/2026-12-09-model-engine-design.md): it serves every
//! family generation, gets each run's pick for the GPU memory free now, fails a job cleanly when it dies, is killed
//! when it ignores a cancel, parks its parts before other GPU work and stops when idle. A fake spawner plays the
//! engine, nvidia-smi and uv: no Python, GPU or download is used.
use crate::common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use ovs_core::models::Models;
use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use ovs_core::{Job, JobSpec, Jobs};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;

/// A 1×1 PNG, what the fake engine "generates".
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

const TONGYI: &str =
    "models--Tongyi-MAI--Z-Image-Turbo/snapshots/f332072aa78be7aecdf3ee76d5c247082da564a6";
const UNSLOTH: &str =
    "models--unsloth--Z-Image-Turbo-GGUF/snapshots/b40f712c569ecfff42f2307dcc43399ae1d71318";

/// What the fake engine does with a run.
#[derive(Debug, Clone, Copy, PartialEq)]
enum OnRun {
    /// Progress, a message, a picture and its result.
    Finish,
    /// Some progress, an out-of-memory line on stderr, then it exits.
    Die,
    /// Still loading a part: it never answers, not even a cancel.
    IgnoreCancel,
}

/// Plays the engine, nvidia-smi and uv.
struct FakeGpu {
    card_gb: f64,
    /// GPU memory other apps use.
    others_gb: Mutex<f64>,
    /// The parts the engine's status says it holds.
    holds: Arc<Mutex<Value>>,
    on_run: Arc<Mutex<OnRun>>,
    /// In order: `spawn engine`, `spawn generate`, `pip …`, `engine got <op>`, `kill`.
    events: Arc<Mutex<Vec<String>>>,
    /// Every request line an engine got.
    got: Arc<Mutex<Vec<Value>>>,
    /// Each engine spawn.
    specs: Mutex<Vec<SpawnSpec>>,
    /// nvidia-smi cannot say how much memory is used (an old driver).
    smi_fails: Mutex<bool>,
    /// The engine does not answer `status` (busy moving a part).
    mute_status: Arc<Mutex<bool>>,
    /// A path whose presence the engine notes when it gets `quit` (`engine got quit (watched there: …)`).
    watch: Arc<Mutex<Option<PathBuf>>>,
    /// A fake pip waits for a permit here before it finishes (`None`: it finishes at once).
    pip_gate: Mutex<Option<Arc<tokio::sync::Semaphore>>>,
}

impl FakeGpu {
    fn new(card_gb: f64) -> Arc<FakeGpu> {
        Arc::new(FakeGpu {
            card_gb,
            others_gb: Mutex::new(0.0),
            holds: Arc::new(Mutex::new(json!([]))),
            on_run: Arc::new(Mutex::new(OnRun::Finish)),
            events: Arc::new(Mutex::new(Vec::new())),
            got: Arc::new(Mutex::new(Vec::new())),
            specs: Mutex::new(Vec::new()),
            smi_fails: Mutex::new(false),
            mute_status: Arc::new(Mutex::new(false)),
            watch: Arc::new(Mutex::new(None)),
            pip_gate: Mutex::new(None),
        })
    }
    fn events(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }
    fn engine_spawns(&self) -> usize {
        self.specs.lock().unwrap().len()
    }
    /// The run requests engines got.
    fn runs(&self) -> Vec<Value> {
        self.got
            .lock()
            .unwrap()
            .iter()
            .filter(|v| v["op"] == "run")
            .cloned()
            .collect()
    }
    fn got_op(&self, op: &str) -> bool {
        self.got.lock().unwrap().iter().any(|v| v["op"] == op)
    }
}

struct FakeChild {
    exit: Option<tokio::sync::oneshot::Receiver<i32>>,
    kill: CancellationToken,
    events: Arc<Mutex<Vec<String>>>,
}

impl ChildProc for FakeChild {
    fn wait(&mut self) -> BoxFuture<'_, std::io::Result<Option<i32>>> {
        Box::pin(async move {
            let Some(r) = self.exit.as_mut() else {
                return Ok(Some(1));
            };
            let code = r.await.unwrap_or(1);
            self.exit = None;
            Ok(Some(code))
        })
    }
    fn start_kill(&mut self) -> std::io::Result<()> {
        self.events.lock().unwrap().push("kill".into());
        self.kill.cancel();
        Ok(())
    }
}

fn mib(gb: f64) -> u64 {
    (gb * 1024.0).round() as u64
}

fn gpu_gb(holds: &Value) -> f64 {
    holds
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["place"] == "gpu")
        .filter_map(|p| p["gb"].as_f64())
        .sum()
}

async fn say(out: &mut tokio::io::DuplexStream, v: Value) {
    let _ = out.write_all(format!("{v}\n").as_bytes()).await;
}

/// The engine: `{"ready":true}`, then one answer per request line, as the protocol says.
#[allow(clippy::too_many_arguments)]
async fn play_engine(
    stdin: tokio::io::DuplexStream,
    mut out: tokio::io::DuplexStream,
    mut err: tokio::io::DuplexStream,
    done: tokio::sync::oneshot::Sender<i32>,
    kill: CancellationToken,
    holds: Arc<Mutex<Value>>,
    on_run: Arc<Mutex<OnRun>>,
    events: Arc<Mutex<Vec<String>>>,
    got: Arc<Mutex<Vec<Value>>>,
    mute_status: Arc<Mutex<bool>>,
    watch: Arc<Mutex<Option<PathBuf>>>,
) {
    say(&mut out, json!({"ready": true})).await;
    let mut lines = BufReader::new(stdin).lines();
    let code = loop {
        let line = tokio::select! {
            l = lines.next_line() => l,
            () = kill.cancelled() => break 137,
        };
        let Ok(Some(line)) = line else {
            break 0;
        };
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        got.lock().unwrap().push(req.clone());
        let op = req["op"].as_str().unwrap_or_default().to_string();
        events.lock().unwrap().push(format!("engine got {op}"));
        if op == "quit"
            && let Some(w) = watch.lock().unwrap().clone()
        {
            events
                .lock()
                .unwrap()
                .push(format!("engine got quit (watched there: {})", w.exists()));
        }
        let id = req["id"].clone();
        match op.as_str() {
            "run" => {
                let mode = *on_run.lock().unwrap();
                match mode {
                    OnRun::Finish => {
                        let dir = PathBuf::from(req["out"].as_str().unwrap());
                        std::fs::write(dir.join("image.png"), PNG).unwrap();
                        say(&mut out, json!({"id": id, "progress": 0.5})).await;
                        say(
                            &mut out,
                            json!({"id": id, "message": "Denoising: step 4 of 8"}),
                        )
                        .await;
                        say(
                            &mut out,
                            json!({"id": id, "result": {"kind": "image", "files": ["image.png"], "seed": 7,
                                "variants": {"transformer": "fp8"},
                                "timing": {"loadS": 3.0, "stepS": 1.5, "steps": 8, "totalS": 20.0}}}),
                        )
                        .await;
                    }
                    OnRun::Die => {
                        say(&mut out, json!({"id": id, "progress": 0.2})).await;
                        let _ = err
                            .write_all(b"torch.OutOfMemoryError: CUDA out of memory. Tried to allocate 2.00 GiB\n")
                            .await;
                        break 1;
                    }
                    OnRun::IgnoreCancel => {
                        say(
                            &mut out,
                            json!({"id": id, "message": "Loading the transformer…"}),
                        )
                        .await;
                    }
                }
            }
            "status" if *mute_status.lock().unwrap() => {}
            "status" => {
                let parts = holds.lock().unwrap().clone();
                say(
                    &mut out,
                    json!({"status": {"parts": parts, "vramFreeGb": null, "ramGb": 16.0}}),
                )
                .await;
            }
            "park" => say(&mut out, json!({"parked": true})).await,
            "unload" => say(&mut out, json!({"unloaded": true})).await,
            "quit" => break 0,
            _ => {}
        }
    };
    drop(out);
    drop(err);
    let _ = done.send(code);
}

impl Spawner for FakeGpu {
    fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<Spawned> {
        let program = spec.program.to_string_lossy().to_string();
        let args: Vec<String> = spec
            .args
            .iter()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        let args = with_requirements(args);
        let (mut out_w, out_r) = tokio::io::duplex(1 << 16);
        let (err_w, err_r) = tokio::io::duplex(1 << 16);
        let (in_w, mut in_r) = tokio::io::duplex(1 << 16);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let kill = CancellationToken::new();
        let events = self.events.clone();
        if args.last().map(String::as_str) == Some("engine") {
            events.lock().unwrap().push("spawn engine".into());
            self.specs.lock().unwrap().push(spec.clone());
            tokio::spawn(play_engine(
                in_r,
                out_w,
                err_w,
                tx,
                kill.clone(),
                self.holds.clone(),
                self.on_run.clone(),
                events.clone(),
                self.got.clone(),
                self.mute_status.clone(),
                self.watch.clone(),
            ));
        } else {
            let mut text = String::new();
            let mut code = 0;
            let mut read_stdin = false;
            let mut gate = None;
            let mut pip_done = None;
            if program == "nvidia-smi" {
                let usage = args.iter().any(|a| a.contains("memory.used"));
                if usage && *self.smi_fails.lock().unwrap() {
                    code = 1;
                } else if usage {
                    let used =
                        *self.others_gb.lock().unwrap() + gpu_gb(&self.holds.lock().unwrap());
                    text = format!("3, {}, {}, NVIDIA Test GPU\n", mib(used), mib(self.card_gb));
                } else {
                    text = format!("NVIDIA Test GPU, {}\n", mib(self.card_gb));
                }
            } else if args.first().map(String::as_str) == Some("venv") {
                let env = PathBuf::from(args.last().unwrap());
                let py = if cfg!(windows) {
                    env.join("Scripts").join("python.exe")
                } else {
                    env.join("bin").join("python")
                };
                std::fs::create_dir_all(py.parent().unwrap()).unwrap();
                std::fs::write(&py, "").unwrap();
            } else if args[0] == "pip" && args[1] != "install" {
                // What the environment has (nothing), and whether it goes together (it does).
            } else if args[0] == "pip" {
                events
                    .lock()
                    .unwrap()
                    .push(format!("pip {}", args.join(" ")));
                text = "Installed 1 package\n".into();
                gate = self.pip_gate.lock().unwrap().clone();
                if gate.is_some() {
                    pip_done = Some(events.clone());
                }
            } else if args.iter().any(|a| a == "fetch") {
                read_stdin = true;
                text = format!("{}\n", json!({"progress": 1.0}));
            } else if args.iter().any(|a| a == "generate") {
                events.lock().unwrap().push("spawn generate".into());
                read_stdin = true;
                text = format!(
                    "{}\n",
                    json!({"result": {"kind": "captions", "segments": [{"start": 0.0, "end": 1.0, "text": "Hi."}]}})
                );
            } else {
                code = 1;
            }
            tokio::spawn(async move {
                if let Some(g) = gate {
                    let _ = g.acquire().await.map(|p| p.forget());
                    if let Some(e) = pip_done {
                        e.lock().unwrap().push("pip done".into());
                    }
                }
                if read_stdin {
                    let mut s = String::new();
                    let _ = in_r.read_to_string(&mut s).await;
                }
                let _ = out_w.write_all(text.as_bytes()).await;
                drop(out_w);
                drop(err_w);
                drop(in_r);
                let _ = tx.send(code);
            });
        }
        Ok(Spawned {
            stdin: Some(Box::new(in_w)),
            stdout: Some(Box::new(out_r)),
            stderr: Some(Box::new(err_r)),
            child: Box::new(FakeChild {
                exit: Some(rx),
                kill,
                events,
            }),
        })
    }
}

struct NoFetch;
impl ovs_core::agent_install::Fetch for NoFetch {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::Error::other(format!("no network in tests: {url}")))
    }
}

fn system(vram: f64, ram: f64) -> ovs_core::models::sysinfo::SystemInfo {
    ovs_core::models::sysinfo::SystemInfo {
        os: crate::common::nvidia_pc().os.to_string(),
        gpu: ovs_core::models::gpu::Gpu {
            vendor: "nvidia".into(),
            name: "NVIDIA Test GPU".into(),
            vram_gb: vram,
        },
        ram_gb: ram,
        free_disk_gb: 300.0,
    }
}

/// A folder holding the shipped Z-Image Turbo recipe and family (`recipes/` beside `families/`).
fn family_root() -> Tmp {
    let root = Tmp::new("ovs-engine-");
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
    root
}

fn new_models(root: &Tmp, home: &Tmp, gpu: &Arc<FakeGpu>, ram_gb: f64) -> Arc<Models> {
    let m = Arc::new(crate::common::models(
        root.path().join("recipes"),
        PathBuf::from("engine"),
        home.path().to_path_buf(),
        gpu.clone(),
        Arc::new(NoFetch),
        Some(system(gpu.card_gb, ram_gb).gpu),
    ));
    m.set_system_for_tests(Some(system(gpu.card_gb, ram_gb)));
    m
}

const FAMILY_PACKAGES: [&str; 6] = [
    "diffusers>=0.43",
    "transformers>=5",
    "accelerate>=1.16",
    "sentencepiece",
    "pillow",
    "gguf",
];

/// Z-Image Turbo installed with every variant (or `variants`), its packages as `packages`, and the env's python.
fn install(m: &Models, variants: Value, packages: &[&str]) {
    let marker = m.paths.marker("z-image-turbo");
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    std::fs::write(
        &marker,
        json!({"id": "z-image-turbo", "packages": packages, "files": [], "variants": variants, "at": 1}).to_string(),
    )
    .unwrap();
    let py = m.paths.python();
    std::fs::create_dir_all(py.parent().unwrap()).unwrap();
    std::fs::write(&py, "").unwrap();
}

fn every_variant() -> Value {
    json!({"text_encoder": ["bf16", "fp8"], "transformer": ["bf16", "fp8", "q8", "q6", "q4"], "vae": ["bf16"]})
}

/// Models with Z-Image Turbo installed and a job queue, without the HTTP server (so tokio's clock can be paused).
struct Bench {
    root: Tmp,
    _home: Tmp,
    m: Arc<Models>,
    gpu: Arc<FakeGpu>,
    jobs: Jobs,
}

fn bench(card_gb: f64, ram_gb: f64) -> Bench {
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(card_gb);
    let m = new_models(&root, &home, &gpu, ram_gb);
    install(&m, every_variant(), &FAMILY_PACKAGES);
    Bench {
        root,
        _home: home,
        m,
        gpu,
        jobs: Jobs::new(None),
    }
}

impl Bench {
    /// Starts a generation job that runs through the engines; its id.
    fn generate(&self, prompt: &str) -> String {
        let (m, r) = (
            self.m.clone(),
            self.m.recipe("z-image-turbo").expect("the recipe"),
        );
        let out = self
            .root
            .path()
            .join("out")
            .join(format!("{}", self.jobs.list().len()));
        let inputs = json!({"prompt": prompt}).as_object().unwrap().clone();
        self.jobs
            .add(JobSpec::new(
                "generate",
                "Generate",
                true,
                move |ctx| async move {
                    std::fs::create_dir_all(&out).unwrap();
                    m.engines.run(&m, &ctx, &r, &inputs, &out).await
                },
            ))
            .id
    }

    async fn ended(&self, id: &str) -> Job {
        for _ in 0..3000 {
            if let Some(j) = self.jobs.get(id)
                && !j.state.is_live()
            {
                return j;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("job {id} did not end");
    }

    async fn generate_done(&self, prompt: &str) -> Job {
        let id = self.generate(prompt);
        let j = self.ended(&id).await;
        assert_eq!(j.state, ovs_core::JobState::Done, "{j:?}");
        j
    }
}

fn hub(m: &Models) -> PathBuf {
    m.paths.models().join("hf").join("hub")
}

// --- through the HTTP API, like the studio and agents use it ----------------------------------------------------

/// The core with a project and a video asset, its generator on `m`.
async fn core_with(home: Tmp, m: Arc<Models>) -> Core {
    let uv = m.paths.uv();
    std::fs::create_dir_all(uv.parent().unwrap()).unwrap();
    std::fs::write(&uv, "").unwrap();
    let core = Core::boot_with(Boot {
        home: Some(home),
        models: Some(m),
        ..Default::default()
    })
    .await;
    let dir = core.tmp.path().join("proj");
    let r = core
        .api(
            "POST",
            "/api/project/create",
            Some(json!({"dir": dir.to_string_lossy(), "name": "P"})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = core
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": [{"op": "addAsset", "asset": asset_json()}]})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    core
}

async fn job_done(core: &Core, id: &str) -> Value {
    for _ in 0..1500 {
        let j = core
            .api("GET", &format!("/api/jobs/{id}"), None)
            .await
            .json();
        if ["done", "failed", "cancelled"].contains(&j["state"].as_str().unwrap_or("")) {
            return j;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("job {id} did not end");
}

async fn api_generate(core: &Core, model: &str, inputs: Value) -> Value {
    let r = core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": model, "inputs": inputs, "actor": agent()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    job_done(core, r.json()["id"].as_str().unwrap()).await
}

/// Every generation's timing is kept with its model: list_models shows the last one (seconds per step, at what size),
/// so a slow model is visible to the user and agents (spec 2026-12-19-model-speed-design.md in ovs-dev).
#[tokio::test(flavor = "multi_thread")]
async fn a_generate_result_with_timing_is_kept_for_list_models() {
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(32.0);
    let m = new_models(&root, &home, &gpu, 64.0);
    install(&m, every_variant(), &FAMILY_PACKAGES);
    let core = core_with(home, m.clone()).await;
    let speed = |core_models: &Value| {
        core_models["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == "z-image-turbo")
            .unwrap()["speed"]
            .clone()
    };
    assert!(speed(&core.get("/api/models").await.json()).is_null());
    let done = api_generate(
        &core,
        "z-image-turbo",
        json!({"prompt": "a fox", "aspect": "9:16"}),
    )
    .await;
    assert_eq!(done["state"], "done", "{done}");
    let s = speed(&core.get("/api/models").await.json());
    assert_eq!(s["stepS"], 1.5, "{s}");
    assert_eq!(s["steps"], 8, "{s}");
    assert_eq!(s["aspect"], "9:16", "{s}");
    // which variants ran: an fp8 run and a GGUF run of one model are not the same speed
    assert_eq!(s["variants"], json!({"transformer": "fp8"}), "{s}");
    assert!(s["at"].as_u64().unwrap() > 1_700_000_000, "{s}");
    // Kept with the model: it survives a new core (a file under the models folder).
    assert!(m.paths.models().join("speed.json").exists());
}

/// Another model than the engine last ran: a fresh engine takes over. Dropping the previous model's parts in the engine
/// left what its own code still referenced (LTX-2.5 kept 34 GB of RAM alive), and FLUX loaded on top to 92% commit.
#[tokio::test(flavor = "multi_thread")]
async fn another_model_starts_a_fresh_engine_and_the_same_model_keeps_it() {
    let root = family_root();
    let other = |p: &str| p.replace("z-image-turbo", "z-image-other");
    for (dir, file) in [("recipes", "recipe.json"), ("families", "family.json")] {
        let from = root.path().join(dir).join("z-image-turbo").join(file);
        let to = root.path().join(dir).join("z-image-other");
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(
            to.join(file),
            other(&std::fs::read_to_string(from).unwrap()),
        )
        .unwrap();
    }
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(32.0);
    let m = new_models(&root, &home, &gpu, 64.0);
    install(&m, every_variant(), &FAMILY_PACKAGES);
    let marker = m.paths.marker("z-image-other");
    std::fs::write(
        &marker,
        other(&std::fs::read_to_string(m.paths.marker("z-image-turbo")).unwrap()),
    )
    .unwrap();
    let core = core_with(home, m.clone()).await;
    let mut logs = Vec::new();
    for model in ["z-image-turbo", "z-image-other", "z-image-other"] {
        let done = api_generate(&core, model, json!({"prompt": "a fox"})).await;
        assert_eq!(done["state"], "done", "{done}");
        logs.push(done["log"].to_string());
    }
    assert_eq!(gpu.engine_spawns(), 2, "{:?}", gpu.events());
    assert!(logs[1].contains("another model"), "{}", logs[1]);
    assert!(!logs[2].contains("another model"), "{}", logs[2]);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_engine_serves_two_generations() {
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(32.0);
    let m = new_models(&root, &home, &gpu, 64.0);
    install(&m, every_variant(), &FAMILY_PACKAGES);
    let core = core_with(home, m.clone()).await;
    for prompt in ["a red fox", "a blue whale"] {
        let done = api_generate(&core, "z-image-turbo", json!({"prompt": prompt})).await;
        assert_eq!(done["state"], "done", "{done}");
        assert_eq!(
            done["result"]["assets"].as_array().unwrap().len(),
            1,
            "{done}"
        );
    }
    assert_eq!(gpu.engine_spawns(), 1, "{:?}", gpu.events());
    let project = core.api("GET", "/api/project", None).await.json();
    let pictures = project["project"]["assets"]
        .as_object()
        .unwrap()
        .values()
        .filter(|a| a["kind"] == "image")
        .count();
    assert_eq!(pictures, 2, "{project}");
    // Started as the engine: offline, UTF-8 output, the parked-parts ceiling (half of 64 GB).
    let spec = gpu.specs.lock().unwrap()[0].clone();
    let args: Vec<String> = spec
        .args
        .iter()
        .map(|a| a.to_string_lossy().to_string())
        .collect();
    assert_eq!(args, vec!["-m", "ovs_engine", "engine"]);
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
    for (k, v) in [
        ("HF_HUB_OFFLINE", "1"),
        ("PYTHONUTF8", "1"),
        ("OVS_ENGINE_RAM_GB", "32"),
        // The engine never reads a token Hugging Face's own tools saved, and is never given the account's.
        ("HF_HUB_DISABLE_IMPLICIT_TOKEN", "1"),
    ] {
        assert!(
            env.iter().any(|(a, b)| a == k && b == v),
            "{k}={v} in {env:?}"
        );
    }
    assert!(!env.iter().any(|(k, _)| k == "HF_TOKEN"), "{env:?}");
    let removed: Vec<String> = spec
        .env_remove
        .iter()
        .map(|k| k.to_string_lossy().to_string())
        .collect();
    assert!(removed.contains(&"HF_TOKEN".to_string()), "{removed:?}");
    // A mirror the user's shell points Hugging Face's tools at is not inherited either.
    assert!(removed.contains(&"HF_ENDPOINT".to_string()), "{removed:?}");
    assert!(spec.stdin_piped);
}

#[tokio::test]
async fn progress_and_messages_reach_the_job() {
    let b = bench(32.0, 64.0);
    let mut seen = b.jobs.subscribe();
    let id = b.generate("a red fox");
    let j = b.ended(&id).await;
    assert_eq!(j.state, ovs_core::JobState::Done, "{j:?}");
    assert!(
        j.log.iter().any(|l| l.contains("Denoising: step 4 of 8")),
        "{:?}",
        j.log
    );
    assert_eq!(j.result.as_ref().unwrap()["files"], json!(["image.png"]));
    let mut progress = Vec::new();
    while let Ok(job) = seen.try_recv() {
        if job.id == id {
            progress.push(job.progress);
        }
    }
    // The engine's 0.5 of the run, inside the job's own span (0 to 0.95).
    assert!(
        progress.iter().any(|p| (p - 0.475).abs() < 1e-9),
        "{progress:?}"
    );
}

#[tokio::test]
async fn the_pick_goes_to_the_engine() {
    // 6 GB free (a 6 GB card): Balanced steps the transformer down to q4 and keeps the fp8 encoder in RAM.
    // (On 8 GB the rule picks the fp8 transformer: see the_margin_keeps_an_8_gb_encoder_off_an_8_gb_card.)
    let b = bench(6.0, 32.0);
    b.generate_done("a red fox").await;
    let run = &b.gpu.runs()[0];
    assert_eq!(
        run["pick"],
        json!({
            "text_encoder": {"variant": "fp8", "place": "ramThenGpu"},
            "transformer": {"variant": "q4", "place": "gpu"},
            "vae": {"variant": "bf16", "place": "gpu"}
        }),
        "{run}"
    );
    let hub = hub(&b.m);
    let path = |v: &Value| PathBuf::from(v.as_str().unwrap());
    assert_eq!(
        path(&run["files"]["transformer"]),
        hub.join(UNSLOTH).join("z-image-turbo-Q4_K_M.gguf")
    );
    assert_eq!(
        path(&run["files"]["text_encoder"]),
        hub.join(TONGYI).join("text_encoder")
    );
    assert_eq!(path(&run["files"]["vae"]), hub.join(TONGYI).join("vae"));
    assert_eq!(path(&run["files"]["shared"]), hub.join(TONGYI));
    assert_eq!(
        path(&run["family"]),
        b.root.path().join("families").join("z-image-turbo")
    );
    assert_eq!(run["inputs"], json!({"prompt": "a red fox"}));
    assert!(run["id"].is_string() && run["out"].is_string(), "{run}");
}

#[tokio::test]
async fn the_margin_keeps_an_8_gb_encoder_off_an_8_gb_card() {
    // Without a margin the bf16 encoder (8.0 GB) would be picked to move onto an 8 GB card when used; CUDA's own
    // memory makes that fail on a real card.
    let b = bench(8.0, 32.0);
    b.generate_done("a red fox").await;
    let run = &b.gpu.runs()[0];
    assert_eq!(
        run["pick"]["text_encoder"],
        json!({"variant": "fp8", "place": "ramThenGpu"}),
        "{run}"
    );
    assert_eq!(run["pick"]["transformer"]["variant"], "fp8", "{run}");
}

#[tokio::test]
async fn another_app_holding_vram_shrinks_the_budget() {
    // A 32 GB card would run everything in bf16 on the GPU; with 20 GB used by a game, 12 GB are free.
    let b = bench(32.0, 64.0);
    *b.gpu.others_gb.lock().unwrap() = 20.0;
    b.generate_done("a red fox").await;
    let first = b.gpu.runs()[0]["pick"].clone();
    // 11 GB less the 2 GB kept free to compute in: Balanced steps the encoder and the transformer down so every part is
    // on the GPU at once (fp8 4.0 + q4 4.2 + 0.4), rather than parking the bf16 encoder in RAM.
    assert_eq!(first["transformer"]["variant"], "q4", "{first}");
    assert_eq!(
        first["text_encoder"],
        json!({"variant": "fp8", "place": "gpu"})
    );
    // What the engine itself holds on the GPU counts as free for its next run.
    *b.gpu.holds.lock().unwrap() = json!([
        {"family": "z-image-turbo", "part": "transformer", "variant": "fp8", "place": "gpu", "gb": 6.3},
        {"family": "z-image-turbo", "part": "text_encoder", "variant": "bf16", "place": "gpu", "gb": 8.0},
        {"family": "z-image-turbo", "part": "vae", "variant": "bf16", "place": "gpu", "gb": 0.4},
        {"family": "z-image-turbo", "part": "other", "variant": "bf16", "place": "ram", "gb": 3.0}
    ]);
    *b.gpu.others_gb.lock().unwrap() = 14.0;
    // 32 - (14 + 14.7) = 3.3 GB free now, + 14.7 the engine holds, - 1 GB margin = 17 GB: the bf16 encoder (8.0) and
    // the fp8 transformer (6.3) fit on the GPU together, so nothing waits in RAM.
    b.generate_done("a blue whale").await;
    let second = b.gpu.runs()[1]["pick"].clone();
    assert_eq!(
        second["transformer"],
        json!({"variant": "fp8", "place": "gpu"}),
        "{second}"
    );
    assert_eq!(
        second["text_encoder"],
        json!({"variant": "bf16", "place": "gpu"}),
        "{second}"
    );
    assert_eq!(b.gpu.engine_spawns(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_8_gb_card_installs_what_it_runs_without_offloading() {
    // A real 8 GB card with the desktop holding 0.8 GB. Installing plans with 8 - 1.0 (margin) - 0.8 (desktop) = 6.2 GB
    // (Balanced, 16 GB of RAM for models):
    //   bf16 everywhere 20.9 → transformer fp8 (6.3) → encoder fp8 (4.0) → the transformer (6.3 + 0.4 VAE = 6.7 > 6.2)
    //   steps past q8 (7.95, bigger) to q6 (5.93 + 0.4 = 6.33 > 6.2) and q4 (4.24 + 0.4 = 4.64 ≤ 6.2), the fp8 encoder
    //   (4.0 ≤ 6.2) waiting in RAM: text_encoder fp8, transformer q4, vae bf16.
    // The run plans with what is free now: 8 - 0.8 = 7.2, less the 1 GB margin = 6.2 GB. The bf16 encoder counts as
    // installed (the same files as fp8) but at 8.0 GB it cannot move in, so it steps to fp8: nothing streams from RAM.
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(8.0);
    *gpu.others_gb.lock().unwrap() = 0.8;
    let m = new_models(&root, &home, &gpu, 32.0);
    let core = core_with(home, m.clone()).await;
    let job = core
        .api("POST", "/api/models/z-image-turbo/install", None)
        .await;
    assert_eq!(job.status, 200, "{}", job.text());
    let done = job_done(&core, job.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    let marker: Value =
        serde_json::from_str(&std::fs::read_to_string(m.paths.marker("z-image-turbo")).unwrap())
            .unwrap();
    assert_eq!(
        marker["variants"],
        json!({"text_encoder": ["fp8"], "transformer": ["q4"], "vae": ["bf16"]}),
        "{marker}"
    );
    let done = api_generate(&core, "z-image-turbo", json!({"prompt": "a red fox"})).await;
    assert_eq!(done["state"], "done", "{done}");
    let run = &gpu.runs()[0];
    assert_eq!(
        run["pick"],
        json!({
            "text_encoder": {"variant": "fp8", "place": "ramThenGpu"},
            "transformer": {"variant": "q4", "place": "gpu"},
            "vae": {"variant": "bf16", "place": "gpu"}
        }),
        "{run}"
    );
    let log = done["log"].to_string();
    assert!(!log.contains("slower"), "{log}");
}

#[tokio::test]
async fn without_nvidia_smi_the_card_alone_is_the_budget() {
    // nvidia-smi cannot say what is used: the run plans with the 12 GB card less the margin (11 GB), not with the card
    // plus what the engine holds (12 + 8 - 1 = 19 GB would put the 12.5 GB bf16 transformer on a 12 GB card).
    let b = bench(12.0, 64.0);
    b.generate_done("a red fox").await;
    *b.gpu.holds.lock().unwrap() = json!([
        {"family": "z-image-turbo", "part": "transformer", "variant": "fp8", "place": "gpu", "gb": 6.3},
        {"family": "z-image-turbo", "part": "text_encoder", "variant": "fp8", "place": "gpu", "gb": 1.3},
        {"family": "z-image-turbo", "part": "vae", "variant": "bf16", "place": "gpu", "gb": 0.4}
    ]);
    *b.gpu.smi_fails.lock().unwrap() = true;
    b.generate_done("a blue whale").await;
    let second = b.gpu.runs()[1]["pick"].clone();
    // 11 GB less the 2 GB kept free to compute in: the transformer steps below fp8, never up to bf16.
    assert_eq!(
        second["transformer"],
        json!({"variant": "q4", "place": "gpu"}),
        "{second}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_slow_status_answer_falls_back_within_ten_seconds() {
    // The studio asks every few seconds; an engine busy moving a part must not hold /api/status for two minutes.
    let b = bench(32.0, 64.0);
    b.generate_done("a red fox").await;
    *b.gpu.mute_status.lock().unwrap() = true;
    let asked = tokio::time::Instant::now();
    let s = b.m.engines.status().await;
    let waited = asked.elapsed();
    assert!(
        waited >= Duration::from_secs(10) && waited < Duration::from_secs(11),
        "{waited:?}"
    );
    assert_eq!(s["running"], true, "{s}");
}

#[tokio::test(flavor = "multi_thread")]
async fn installing_stops_the_engine_before_pip() {
    // pip cannot replace files a running engine has loaded (Windows refuses): an install into the shared environment
    // stops the engine first.
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(32.0);
    let m = new_models(&root, &home, &gpu, 64.0);
    install(&m, every_variant(), &FAMILY_PACKAGES);
    let core = core_with(home, m.clone()).await;
    let done = api_generate(&core, "z-image-turbo", json!({"prompt": "a red fox"})).await;
    assert_eq!(done["state"], "done", "{done}");
    let job = core
        .api("POST", "/api/models/z-image-turbo/install", None)
        .await;
    assert_eq!(job.status, 200, "{}", job.text());
    let done = job_done(&core, job.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    let events = gpu.events();
    let quit = events.iter().position(|e| e == "engine got quit");
    let pip = events.iter().position(|e| e.starts_with("pip "));
    assert!(quit.is_some() && pip.is_some() && quit < pip, "{events:?}");
    assert!(
        done["log"]
            .to_string()
            .contains("Stopping the engine to install"),
        "{done}"
    );
    assert_eq!(
        core.get("/api/models/engine").await.json()["running"],
        false
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_a_family_model_stops_the_engine_before_its_files_go() {
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(32.0);
    let m = new_models(&root, &home, &gpu, 64.0);
    install(&m, every_variant(), &FAMILY_PACKAGES);
    let files = hub(&m).join(TONGYI).join("transformer");
    std::fs::create_dir_all(&files).unwrap();
    std::fs::write(files.join("model.safetensors"), "x").unwrap();
    *gpu.watch.lock().unwrap() = Some(files.clone());
    let core = core_with(home, m.clone()).await;
    let done = api_generate(&core, "z-image-turbo", json!({"prompt": "a red fox"})).await;
    assert_eq!(done["state"], "done", "{done}");
    let r = core.api("DELETE", "/api/models/z-image-turbo", None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let events = gpu.events();
    assert!(
        events
            .iter()
            .any(|e| e == "engine got quit (watched there: true)"),
        "{events:?}"
    );
    assert!(!files.exists());
    assert_eq!(
        core.get("/api/models/engine").await.json()["running"],
        false
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_a_family_model_during_its_run_is_refused() {
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(32.0);
    let m = new_models(&root, &home, &gpu, 64.0);
    install(&m, every_variant(), &FAMILY_PACKAGES);
    let core = core_with(home, m.clone()).await;
    *gpu.on_run.lock().unwrap() = OnRun::IgnoreCancel;
    let r = core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "z-image-turbo", "inputs": {"prompt": "x"}, "actor": agent()})),
        )
        .await;
    let id = r.json()["id"].as_str().unwrap().to_string();
    for _ in 0..1000 {
        if !gpu.runs().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let r = tokio::time::timeout(
        Duration::from_secs(5),
        core.api("DELETE", "/api/models/z-image-turbo", None),
    )
    .await
    .expect("remove must not wait for the run");
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "Busy", "{}", r.text());
    assert!(m.installed("z-image-turbo"));
    core.api("POST", &format!("/api/jobs/{id}/cancel"), None)
        .await;
}

#[tokio::test]
async fn a_dead_engine_fails_the_job_and_the_next_starts_fresh() {
    let b = bench(32.0, 64.0);
    *b.gpu.on_run.lock().unwrap() = OnRun::Die;
    let id = b.generate("a red fox");
    let j = b.ended(&id).await;
    assert_eq!(j.state, ovs_core::JobState::Failed, "{j:?}");
    let error = j.error.clone().unwrap_or_default();
    assert!(error.contains("CUDA out of memory"), "{error}");
    let status = b.m.engines.status().await;
    assert_eq!(status["running"], false, "{status}");
    *b.gpu.on_run.lock().unwrap() = OnRun::Finish;
    b.generate_done("a blue whale").await;
    assert_eq!(b.gpu.engine_spawns(), 2, "{:?}", b.gpu.events());
}

#[tokio::test(start_paused = true)]
async fn cancel_while_loading_kills_after_five_seconds() {
    let b = bench(32.0, 64.0);
    *b.gpu.on_run.lock().unwrap() = OnRun::IgnoreCancel;
    let id = b.generate("a red fox");
    for _ in 0..1000 {
        if !b.gpu.runs().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(!b.gpu.runs().is_empty(), "the run was never sent");
    let asked = tokio::time::Instant::now();
    b.jobs.cancel(&id);
    let j = b.ended(&id).await;
    assert_eq!(j.state, ovs_core::JobState::Cancelled, "{j:?}");
    let waited = asked.elapsed();
    assert!(
        waited >= Duration::from_secs(5) && waited < Duration::from_secs(7),
        "{waited:?}"
    );
    let events = b.gpu.events();
    let cancel = events.iter().position(|e| e == "engine got cancel");
    let kill = events.iter().position(|e| e == "kill");
    assert!(
        cancel.is_some() && kill.is_some() && cancel < kill,
        "{events:?}"
    );
    let cancel_line = b
        .gpu
        .got
        .lock()
        .unwrap()
        .iter()
        .find(|v| v["op"] == "cancel")
        .cloned()
        .unwrap();
    assert_eq!(cancel_line["id"], b.gpu.runs()[0]["id"]);
    assert_eq!(b.m.engines.status().await["running"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn other_gpu_work_parks_the_engine_first() {
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(32.0);
    let m = new_models(&root, &home, &gpu, 64.0);
    install(&m, every_variant(), &FAMILY_PACKAGES);
    // An agent-made model that works, in its own environment.
    let id = "agent-captions";
    let working = m.paths.agent_models().join(id).join("working");
    std::fs::create_dir_all(&working).unwrap();
    std::fs::write(
        working.join("recipe.json"),
        json!({
            "id": id, "name": "Agent captions", "kind": "captions", "license": "MIT", "commercial": true,
            "vramGb": 2, "diskGb": 1, "python": {"packages": [], "torch": true},
            "files": [{"repo": "someone/captions", "revision": "0123456789012345678901234567890123456789"}],
            "inputs": [{"id": "text", "type": "text", "label": "Text", "required": true}],
            "output": "captions"
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        m.paths.marker(id),
        json!({"id": id, "packages": [], "files": [], "at": 1}).to_string(),
    )
    .unwrap();
    let py = ovs_core::models::Paths::python_in(&m.paths.model_env(id));
    std::fs::create_dir_all(py.parent().unwrap()).unwrap();
    std::fs::write(&py, "").unwrap();
    let core = core_with(home, m.clone()).await;
    let done = api_generate(&core, "z-image-turbo", json!({"prompt": "a red fox"})).await;
    assert_eq!(done["state"], "done", "{done}");
    let done = api_generate(&core, id, json!({"text": "hello"})).await;
    assert_eq!(done["state"], "done", "{done}");
    let events = gpu.events();
    let park = events.iter().position(|e| e == "engine got park");
    let started = events.iter().position(|e| e == "spawn generate");
    assert!(
        park.is_some() && started.is_some() && park < started,
        "{events:?}"
    );
    // Without an engine there is nothing to park.
    let fresh = bench(32.0, 64.0);
    fresh.m.engines.make_room().await;
    assert!(!fresh.gpu.got_op("park"));
    assert_eq!(fresh.gpu.engine_spawns(), 0);
}

#[tokio::test(start_paused = true)]
async fn idle_engine_stops() {
    let b = bench(32.0, 64.0);
    b.generate_done("a red fox").await;
    assert_eq!(b.m.engines.status().await["running"], true);
    // Used a moment ago: not idle yet.
    b.m.engines.stop_idle(Duration::from_secs(60)).await;
    assert!(!b.gpu.got_op("quit"));
    tokio::time::sleep(Duration::from_secs(61)).await;
    b.m.engines.stop_idle(Duration::from_secs(60)).await;
    assert!(b.gpu.got_op("quit"), "{:?}", b.gpu.events());
    assert_eq!(b.m.engines.status().await["running"], false);
    // The next generation starts a new one.
    b.generate_done("a blue whale").await;
    assert_eq!(b.gpu.engine_spawns(), 2);
}

#[tokio::test(start_paused = true)]
async fn the_idle_timer_stops_the_engine_after_15_minutes() {
    let b = bench(32.0, 64.0);
    b.generate_done("a red fox").await;
    tokio::time::sleep(Duration::from_secs(14 * 60)).await;
    assert!(!b.gpu.got_op("quit"));
    tokio::time::sleep(Duration::from_secs(2 * 60)).await;
    assert!(b.gpu.got_op("quit"), "{:?}", b.gpu.events());
    assert_eq!(b.m.engines.status().await["running"], false);
}

#[tokio::test]
async fn status_and_free() {
    let b = bench(32.0, 64.0);
    assert_eq!(
        b.m.engines.status().await,
        json!({"running": false, "parts": []})
    );
    b.generate_done("a red fox").await;
    *b.gpu.holds.lock().unwrap() = json!([
        {"family": "z-image-turbo", "part": "transformer", "variant": "bf16", "place": "gpu", "gb": 12.5}
    ]);
    let s = b.m.engines.status().await;
    assert_eq!(s["running"], true, "{s}");
    assert_eq!(s["parts"][0]["part"], "transformer", "{s}");
    // The ceiling for parked parts, as the engine says it.
    assert_eq!(s["ramGb"], 16.0, "{s}");
    b.m.engines.free().await;
    assert!(b.gpu.got_op("unload") && b.gpu.got_op("quit"));
    assert_eq!(b.m.engines.status().await["running"], false);
}

#[tokio::test(start_paused = true)]
async fn status_while_a_run_works_says_what_the_engine_said_last() {
    let b = bench(32.0, 64.0);
    b.generate_done("a red fox").await;
    *b.gpu.holds.lock().unwrap() = json!([
        {"family": "z-image-turbo", "part": "vae", "variant": "bf16", "place": "gpu", "gb": 0.4}
    ]);
    // The next run asks for the status (and keeps it), then works on without answering.
    *b.gpu.on_run.lock().unwrap() = OnRun::IgnoreCancel;
    let id = b.generate("a blue whale");
    for _ in 0..1000 {
        if b.gpu.runs().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let s = b.m.engines.status().await;
    assert_eq!(
        s,
        json!({"running": true, "busy": true, "vramFreeGb": null, "ramGb": 16.0,
            "parts": [{"family": "z-image-turbo", "part": "vae", "variant": "bf16", "place": "gpu", "gb": 0.4}]})
    );
    b.jobs.cancel(&id);
    b.ended(&id).await;
}

// --- the family's packages in the engine environment ---------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn installing_a_family_installs_its_packages() {
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(8.0);
    let m = new_models(&root, &home, &gpu, 32.0);
    let core = core_with(home, m.clone()).await;
    let job = core
        .api("POST", "/api/models/z-image-turbo/install", None)
        .await;
    assert_eq!(job.status, 200, "{}", job.text());
    let done = job_done(&core, job.json()["id"].as_str().unwrap()).await;
    assert_eq!(done["state"], "done", "{done}");
    let pips: Vec<String> = gpu
        .events()
        .into_iter()
        .filter(|e| e.starts_with("pip "))
        .collect();
    assert!(
        pips.iter().any(|p| p.split(' ').any(|a| a == "gguf")),
        "{pips:?}"
    );
    let marker: Value =
        serde_json::from_str(&std::fs::read_to_string(m.paths.marker("z-image-turbo")).unwrap())
            .unwrap();
    assert!(
        marker["packages"]
            .as_array()
            .unwrap()
            .contains(&json!("gguf")),
        "{marker}"
    );
}

#[tokio::test]
async fn missing_packages_stop_the_live_engine_before_pip() {
    // pip cannot replace files a running engine has loaded (Windows refuses): the engine goes first.
    let b = bench(32.0, 64.0);
    b.generate_done("a red fox").await;
    install(&b.m, every_variant(), &FAMILY_PACKAGES[..5]);
    b.generate_done("a blue whale").await;
    let events = b.gpu.events();
    let at = |f: &dyn Fn(&String) -> bool| events.iter().position(f);
    let quit = at(&|e| e == "engine got quit");
    let pip = at(&|e| e.starts_with("pip ") && e.split(' ').any(|a| a == "gguf"));
    let respawn = events
        .iter()
        .enumerate()
        .filter(|(_, e)| *e == "spawn engine")
        .nth(1)
        .map(|(i, _)| i);
    let run2 = events.iter().rposition(|e| e == "engine got run");
    assert!(
        quit.is_some() && quit < pip && pip < respawn && respawn < run2,
        "{events:?}"
    );
    assert_eq!(b.gpu.engine_spawns(), 2);
}

#[tokio::test]
async fn a_run_installs_missing_family_packages_first() {
    // Installed before families had packages of their own: no gguf in the engine environment.
    let b = bench(32.0, 64.0);
    install(&b.m, every_variant(), &FAMILY_PACKAGES[..5]);
    let j = b.generate_done("a red fox").await;
    let events = b.gpu.events();
    let pip = events
        .iter()
        .position(|e| e.starts_with("pip ") && e.split(' ').any(|a| a == "gguf"));
    let run = events.iter().position(|e| e == "engine got run");
    assert!(pip.is_some() && run.is_some() && pip < run, "{events:?}");
    assert!(j.log.iter().any(|l| l.contains("gguf")), "{:?}", j.log);
    // Recorded: the next run installs nothing.
    b.generate_done("a blue whale").await;
    let pips = b
        .gpu
        .events()
        .iter()
        .filter(|e| e.starts_with("pip "))
        .count();
    assert_eq!(pips, 1);
}

// --- the user's settings (quality, idle time, memory share) -----------------------------------------------------

fn save(b: &Bench, f: impl FnOnce(&mut ovs_core::settings::Settings)) {
    let home = &b.m.paths.home;
    let mut s = ovs_core::settings::load_settings(home);
    f(&mut s);
    ovs_core::settings::save_settings(home, &s).unwrap();
}

#[tokio::test]
async fn a_changed_quality_setting_changes_the_next_runs_pick() {
    use ovs_core::models::variants::Quality;
    let b = bench(32.0, 64.0);
    // Balanced (the default): everything fits, so the best variant runs.
    b.generate_done("a red fox").await;
    let first = b.gpu.runs()[0]["pick"].clone();
    assert_eq!(first["transformer"]["variant"], "bf16", "{first}");
    // No restart: the next run reads the setting.
    save(&b, |s| s.model_quality = Quality::Fastest);
    b.generate_done("a blue whale").await;
    let second = b.gpu.runs()[1]["pick"].clone();
    assert_ne!(second["transformer"], first["transformer"], "{second}");
    assert_eq!(b.gpu.engine_spawns(), 1);
}

#[tokio::test]
async fn the_memory_share_setting_sets_the_engines_ceiling() {
    let b = bench(32.0, 64.0);
    save(&b, |s| s.engine_ram_share = 0.25);
    b.generate_done("a red fox").await;
    let spec = b.gpu.specs.lock().unwrap()[0].clone();
    let ceiling = spec
        .env
        .iter()
        .find(|(k, _)| k == "OVS_ENGINE_RAM_GB")
        .map(|(_, v)| v.to_string_lossy().to_string());
    assert_eq!(ceiling.as_deref(), Some("16"), "{:?}", spec.env);
}

#[tokio::test(start_paused = true)]
async fn idle_zero_never_stops_the_engine() {
    let b = bench(32.0, 64.0);
    save(&b, |s| s.engine_idle_minutes = 0);
    b.generate_done("a red fox").await;
    tokio::time::sleep(Duration::from_secs(6 * 60 * 60)).await;
    assert!(!b.gpu.got_op("quit"), "{:?}", b.gpu.events());
    assert_eq!(b.m.engines.status().await["running"], true);
}

#[tokio::test(start_paused = true)]
async fn the_idle_setting_sets_when_the_engine_stops() {
    let b = bench(32.0, 64.0);
    save(&b, |s| s.engine_idle_minutes = 5);
    b.generate_done("a red fox").await;
    tokio::time::sleep(Duration::from_secs(4 * 60)).await;
    assert!(!b.gpu.got_op("quit"));
    tokio::time::sleep(Duration::from_secs(2 * 60)).await;
    assert!(b.gpu.got_op("quit"), "{:?}", b.gpu.events());
}

#[tokio::test(flavor = "multi_thread")]
async fn status_names_the_loaded_parts() {
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(32.0);
    let m = new_models(&root, &home, &gpu, 64.0);
    install(&m, every_variant(), &FAMILY_PACKAGES);
    let core = core_with(home, m.clone()).await;
    let idle = core.get("/api/status").await.json();
    assert_eq!(
        idle["engine"],
        json!({"running": false, "parts": []}),
        "{idle}"
    );
    let done = api_generate(&core, "z-image-turbo", json!({"prompt": "a red fox"})).await;
    assert_eq!(done["state"], "done", "{done}");
    *gpu.holds.lock().unwrap() = json!([
        {"family": "z-image-turbo", "part": "transformer", "variant": "bf16", "place": "gpu", "gb": 12.5}
    ]);
    let s = core.get("/api/status").await.json();
    assert_eq!(s["engine"]["running"], true, "{s}");
    assert_eq!(s["engine"]["parts"][0]["part"], "transformer", "{s}");
    let e = core.get("/api/models/engine").await;
    assert_eq!(e.status, 200, "{}", e.text());
    assert_eq!(e.json()["parts"][0]["part"], "transformer");
}

#[tokio::test(flavor = "multi_thread")]
async fn free_stops_the_engine() {
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(32.0);
    let m = new_models(&root, &home, &gpu, 64.0);
    install(&m, every_variant(), &FAMILY_PACKAGES);
    let core = core_with(home, m.clone()).await;
    let done = api_generate(&core, "z-image-turbo", json!({"prompt": "a red fox"})).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(core.get("/api/models/engine").await.json()["running"], true);
    let r = core.api("POST", "/api/models/engine/free", None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["running"], false, "{}", r.text());
    assert!(gpu.got_op("quit"), "{:?}", gpu.events());
    assert_eq!(
        core.get("/api/models/engine").await.json(),
        json!({"running": false, "parts": []})
    );
}

#[tokio::test]
async fn a_changed_memory_share_restarts_the_engine_with_the_new_ceiling() {
    let b = bench(32.0, 64.0);
    b.generate_done("a red fox").await;
    save(&b, |s| s.engine_ram_share = 0.25);
    b.generate_done("a blue whale").await;
    assert_eq!(b.gpu.engine_spawns(), 2, "{:?}", b.gpu.events());
    assert!(b.gpu.got_op("quit"), "{:?}", b.gpu.events());
    let ceiling = |i: usize| {
        b.gpu.specs.lock().unwrap()[i]
            .env
            .iter()
            .find(|(k, _)| k == "OVS_ENGINE_RAM_GB")
            .map(|(_, v)| v.to_string_lossy().to_string())
    };
    assert_eq!(ceiling(0).as_deref(), Some("32"));
    assert_eq!(ceiling(1).as_deref(), Some("16"));
    // Unchanged: the same engine goes on.
    b.generate_done("a green frog").await;
    assert_eq!(b.gpu.engine_spawns(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn free_answers_busy_while_a_run_holds_the_engine() {
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(32.0);
    let m = new_models(&root, &home, &gpu, 64.0);
    install(&m, every_variant(), &FAMILY_PACKAGES);
    let core = core_with(home, m.clone()).await;
    let done = api_generate(&core, "z-image-turbo", json!({"prompt": "a red fox"})).await;
    assert_eq!(done["state"], "done", "{done}");
    // The next run works on without answering.
    *gpu.on_run.lock().unwrap() = OnRun::IgnoreCancel;
    let r = core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "z-image-turbo", "inputs": {"prompt": "x"}, "actor": agent()})),
        )
        .await;
    let id = r.json()["id"].as_str().unwrap().to_string();
    for _ in 0..1000 {
        if gpu.runs().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let f = tokio::time::timeout(
        Duration::from_secs(5),
        core.api("POST", "/api/models/engine/free", None),
    )
    .await
    .expect("free must not wait for the run");
    assert_eq!(f.status, 409, "{}", f.text());
    assert_eq!(f.json()["error"]["code"], "Busy", "{}", f.text());
    assert!(!gpu.got_op("quit"));
    let s = core.get("/api/models/engine").await.json();
    assert_eq!(s["busy"], true, "{s}");
    core.api("POST", &format!("/api/jobs/{id}/cancel"), None)
        .await;
}

/// Waits (up to 10 s) until `f` holds.
async fn until(f: impl Fn() -> bool) {
    for _ in 0..2000 {
        if f() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the condition never held");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_generation_waits_for_pip_instead_of_starting_an_engine_in_the_environment() {
    // The install stopped the engine and keeps the slot until pip is done: a generation that starts meanwhile must
    // not start an engine that imports from the environment pip is replacing files in.
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(32.0);
    let m = new_models(&root, &home, &gpu, 64.0);
    install(&m, every_variant(), &FAMILY_PACKAGES);
    let core = core_with(home, m.clone()).await;
    let done = api_generate(&core, "z-image-turbo", json!({"prompt": "a red fox"})).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(gpu.engine_spawns(), 1);
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    *gpu.pip_gate.lock().unwrap() = Some(gate.clone());
    let job = core
        .api("POST", "/api/models/z-image-turbo/install", None)
        .await;
    assert_eq!(job.status, 200, "{}", job.text());
    let install_id = job.json()["id"].as_str().unwrap().to_string();
    until(|| gpu.events().iter().any(|e| e.starts_with("pip "))).await;
    let r = core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "z-image-turbo", "inputs": {"prompt": "during pip"}, "actor": agent()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let gen_id = r.json()["id"].as_str().unwrap().to_string();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(gpu.engine_spawns(), 1, "{:?}", gpu.events());
    gate.add_permits(100);
    let done = job_done(&core, &gen_id).await;
    assert_eq!(done["state"], "done", "{done}");
    assert_eq!(job_done(&core, &install_id).await["state"], "done");
    let events = gpu.events();
    let pip = events
        .iter()
        .position(|e| e == "pip done")
        .expect("pip finished");
    let respawn = events
        .iter()
        .enumerate()
        .filter(|(_, e)| *e == "spawn engine")
        .map(|(i, _)| i)
        .nth(1)
        .expect("the generation starts an engine once pip is done");
    assert!(pip < respawn, "{events:?}");
    assert_eq!(gpu.engine_spawns(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removal_holds_the_engine_slot_until_its_files_are_gone() {
    let b = bench(32.0, 64.0);
    b.generate_done("one").await;
    assert_eq!(b.gpu.engine_spawns(), 1);
    let hold = ovs_core::models::install::stop_engine_to_remove(&b.m, "z-image-turbo")
        .await
        .expect("nothing runs");
    assert!(hold.is_some(), "the removal keeps the engine slot");
    let id = b.generate("two");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(b.gpu.engine_spawns(), 1, "{:?}", b.gpu.events());
    b.gpu.events.lock().unwrap().push("removal done".into());
    drop(hold);
    let j = b.ended(&id).await;
    assert_eq!(j.state, ovs_core::JobState::Done, "{j:?}");
    let events = b.gpu.events();
    let removed = events.iter().position(|e| e == "removal done").unwrap();
    let spawn = events.iter().rposition(|e| e == "spawn engine").unwrap();
    assert!(removed < spawn, "{events:?}");
    assert_eq!(b.gpu.engine_spawns(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_install_says_it_waits_for_a_running_generation() {
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(32.0);
    let m = new_models(&root, &home, &gpu, 64.0);
    install(&m, every_variant(), &FAMILY_PACKAGES);
    let core = core_with(home, m.clone()).await;
    *gpu.on_run.lock().unwrap() = OnRun::IgnoreCancel;
    let r = core
        .api(
            "POST",
            "/api/generate",
            Some(json!({"model": "z-image-turbo", "inputs": {"prompt": "x"}, "actor": agent()})),
        )
        .await;
    let gen_id = r.json()["id"].as_str().unwrap().to_string();
    until(|| !gpu.runs().is_empty()).await;
    let job = core
        .api("POST", "/api/models/z-image-turbo/install", None)
        .await;
    let install_id = job.json()["id"].as_str().unwrap().to_string();
    let mut log = String::new();
    for _ in 0..1000 {
        log = core
            .api("GET", &format!("/api/jobs/{install_id}"), None)
            .await
            .json()["log"]
            .to_string();
        if log.contains("Waiting for the running generation to finish") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(
        log.contains("Waiting for the running generation to finish…"),
        "{log}"
    );
    core.api("POST", &format!("/api/jobs/{gen_id}/cancel"), None)
        .await;
    assert_eq!(job_done(&core, &install_id).await["state"], "done");
}

#[tokio::test(flavor = "multi_thread")]
async fn work_queued_behind_an_install_can_be_cancelled_and_says_why() {
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let gpu = FakeGpu::new(32.0);
    let m = new_models(&root, &home, &gpu, 64.0);
    install(&m, every_variant(), &FAMILY_PACKAGES);
    let core = core_with(home, m.clone()).await;
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    *gpu.pip_gate.lock().unwrap() = Some(gate.clone());
    let job = core
        .api("POST", "/api/models/z-image-turbo/install", None)
        .await;
    let install_id = job.json()["id"].as_str().unwrap().to_string();
    until(|| gpu.events().iter().any(|e| e.starts_with("pip "))).await;
    // While the install holds the engine: status says so and Free is refused.
    let s = core.get("/api/models/engine").await.json();
    assert_eq!(s["running"], false, "{s}");
    assert_eq!(s["installing"], true, "{s}");
    let f = core.api("POST", "/api/models/engine/free", None).await;
    assert_eq!(f.status, 409, "{}", f.text());
    assert!(
        f.text().contains("A model is being installed"),
        "{}",
        f.text()
    );
    let r = core
        .api(
            "POST",
            "/api/generate",
            Some(
                json!({"model": "z-image-turbo", "inputs": {"prompt": "queued"}, "actor": agent()}),
            ),
        )
        .await;
    let gen_id = r.json()["id"].as_str().unwrap().to_string();
    for _ in 0..1000 {
        let j = core
            .api("GET", &format!("/api/jobs/{gen_id}"), None)
            .await
            .json();
        if j["log"]
            .to_string()
            .contains("Waiting for the model install to finish…")
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    core.api("POST", &format!("/api/jobs/{gen_id}/cancel"), None)
        .await;
    // Cancelled while pip is still blocked.
    let j = tokio::time::timeout(Duration::from_secs(5), job_done(&core, &gen_id))
        .await
        .expect("the queued generation must end without waiting for pip");
    assert_eq!(j["state"], "cancelled", "{j}");
    assert!(
        j["log"]
            .to_string()
            .contains("Waiting for the model install to finish…"),
        "{j}"
    );
    assert!(!gpu.events().iter().any(|e| e == "pip done"));
    gate.add_permits(100);
    assert_eq!(job_done(&core, &install_id).await["state"], "done");
    assert_eq!(gpu.engine_spawns(), 0);
    assert_eq!(
        core.get("/api/models/engine").await.json()["installing"],
        Value::Null
    );
}
