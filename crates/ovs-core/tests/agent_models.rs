//! Agent-made models (spec: Open-VFX-Studio-dev specs/2026-12-07-agent-made-models-design.md): the user's agent makes a
//! model OVS cannot run yet work on that PC.
use crate::common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use common::*;
use ovs_core::models::Models;
use ovs_core::models::agent::{self, AgentState, Submitted};
use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A recipe as an agent hands it over (OVS fills licence, commercial, size and revision).
pub(crate) fn recipe(id: &str) -> Value {
    json!({
        "id": id,
        "name": "MusicGen small",
        "kind": "audio",
        "capabilities": ["text-to-audio", "music"],
        "summary": "Short music from a text prompt.",
        "vramGb": 4,
        "python": { "packages": ["transformers>=4.40", "scipy"], "torch": true },
        "files": [{ "repo": "facebook/musicgen-small", "allow": ["*.json", "*.safetensors"] }],
        "inputs": [{ "id": "prompt", "type": "text", "label": "Prompt", "required": true }],
        "output": "audio",
        "guide": "Write the prompt as a short description of genre, mood, instruments and tempo, in English; 5 to 15 seconds work best. Source: https://huggingface.co/facebook/musicgen-small"
    })
}

pub(crate) const ADAPTER: &str =
    "def generate(inputs, out, report):\n    return {\"kind\": \"audio\", \"files\": []}\n";

fn example() -> Map<String, Value> {
    json!({ "prompt": "calm piano" })
        .as_object()
        .unwrap()
        .clone()
}

pub(crate) fn submitted(recipe: Value, adapter: &str) -> Submitted {
    Submitted {
        recipe,
        adapter: adapter.to_string(),
        example: example(),
    }
}

/// The number the person says yes to: `files` GB of the model and what its packages weigh in OVS's own list for this PC
/// (from 0.1 GB on a Mac to 4.5 GB on Linux).
fn fetches(req: &Value, files: f64) {
    let gb = |k: &str| req[k].as_f64().unwrap();
    assert!((0.1..5.0).contains(&gb("envGb")), "{req}");
    assert!((gb("totalGb") - gb("envGb") - files).abs() < 0.01, "{req}");
}

fn models_in(home: PathBuf) -> Models {
    let shipped = home.join("shipped-recipes");
    std::fs::create_dir_all(&shipped).unwrap();
    crate::common::models(
        shipped,
        PathBuf::from("engine"),
        home,
        ovs_core::process::real_spawner(),
        Arc::new(ovs_core::agent_install::HttpFetch),
        None,
    )
}

/// A model made with write_model runs in its own environment: one that names a family (which would run in the shared
/// engine environment, past the family checks) is refused.
#[test]
fn write_model_refuses_a_family() {
    let mut r = recipe("musicgen-small");
    r["family"] = json!("musicgen-small");
    let e = agent::check(&submitted(r, ADAPTER), &[]).unwrap_err();
    assert!(
        e.contains("recipe.family") && e.contains("write_family"),
        "{e}"
    );
}

#[test]
fn check_refuses_bad_ids_taken_ids_and_wrong_kinds() {
    let taken = vec!["taken-already".to_string()];
    for bad in ["Bad Id", "../x", "음악", "a", "x/y", "-lead"] {
        let e = agent::check(&submitted(recipe(bad), ADAPTER), &taken).unwrap_err();
        assert!(e.contains("id"), "{bad}: {e}");
    }
    let ok = agent::check(&submitted(recipe("musicgen-small"), ADAPTER), &taken).unwrap();
    assert!(!ok.kept_loaded());
    let mut kept = recipe("musicgen-small");
    kept["keepLoaded"] = json!(true);
    let kept = agent::check(&submitted(kept, ADAPTER), &taken).unwrap();
    assert!(kept.kept_loaded(), "the recipe's to say");
    assert_eq!(serde_json::to_value(&kept).unwrap()["keepLoaded"], true);
    assert_eq!(ok.id, "musicgen-small");
    assert_eq!(ok.source.as_deref(), Some("agent"));
    assert!(!ok.reviewed);

    let e = agent::check(&submitted(recipe("taken-already"), ADAPTER), &taken).unwrap_err();
    assert!(
        e.contains("taken-already") && e.contains("another id"),
        "{e}"
    );
    // The collection's, which has its id without a prefix, whether the list is here yet or not.
    let e = agent::check(&submitted(recipe("z-image-turbo"), ADAPTER), &[]).unwrap_err();
    assert!(e.contains("another id"), "{e}");

    let mut smell = recipe("smelly");
    smell["kind"] = json!("smell");
    let e = agent::check(&submitted(smell, ADAPTER), &taken).unwrap_err();
    assert!(e.contains("kind"), "{e}");

    let e = agent::check(&submitted(recipe("no-generate"), "print('hi')\n"), &taken).unwrap_err();
    assert!(e.contains("generate"), "{e}");

    let mut bad_repo = recipe("bad-repo");
    bad_repo["files"] = json!([{ "repo": "not a repo" }]);
    let e = agent::check(&submitted(bad_repo, ADAPTER), &taken).unwrap_err();
    assert!(e.contains("repo"), "{e}");

    // A guide from the model's official documentation (how to use and prompt it, with the link) is required.
    let mut no_guide = recipe("no-guide");
    no_guide.as_object_mut().unwrap().remove("guide");
    let e = agent::check(&submitted(no_guide, ADAPTER), &taken).unwrap_err();
    assert!(e.contains("guide"), "{e}");
    let mut no_link = recipe("no-link");
    no_link["guide"] = json!(
        "Write good prompts. Describe the music you want in detail, with mood and instruments and tempo."
    );
    let e = agent::check(&submitted(no_link, ADAPTER), &taken).unwrap_err();
    assert!(e.contains("guide") && e.contains("link"), "{e}");
    // Package entries are packages, not uv options; PyTorch goes through python.torch.
    for bad in [
        "--python=C:/x/python.exe",
        "-r reqs.txt",
        "torch",
        "torchvision>=0.20",
    ] {
        let mut r = recipe("bad-package");
        r["python"]["packages"] = json!([bad]);
        let e = agent::check(&submitted(r, ADAPTER), &taken).unwrap_err();
        assert!(e.contains("packages"), "{bad}: {e}");
    }
    // Patterns are the simple kind the approval can count exactly.
    for bad in ["model-0000?.safetensors", "[ab].json", "text_encoder/"] {
        let mut r = recipe("bad-pattern");
        r["files"][0]["allow"] = json!([bad]);
        let e = agent::check(&submitted(r, ADAPTER), &taken).unwrap_err();
        assert!(e.contains("allow"), "{bad}: {e}");
    }
    // The example must fit the form (the try run uses it).
    let mut s = submitted(recipe("bad-example"), ADAPTER);
    s.example = Map::new();
    let e = agent::check(&s, &taken).unwrap_err();
    assert!(e.contains("example"), "{e}");

    // What the agent says about licence or review is not taken: OVS fills those.
    let mut claims = recipe("claims");
    claims["license"] = json!("MIT");
    claims["commercial"] = json!(true);
    claims["reviewed"] = json!(true);
    let r = agent::check(&submitted(claims, ADAPTER), &taken).unwrap();
    assert!(!r.reviewed && !r.commercial, "{r:?}");
    assert_ne!(r.license, "MIT");
}

#[test]
fn a_promoted_model_is_listed_with_source_agent_and_next_is_not() {
    let tmp = Tmp::new("ovs-agent-models-");
    let home = tmp.path().join("내 모델 폴더");
    let m = models_in(home);
    let r = agent::check(&submitted(recipe("musicgen-small"), ADAPTER), &[]).unwrap();

    let next = agent::save_next(&m.paths, &r, ADAPTER, &example()).unwrap();
    assert!(next.join("adapter.py").is_file() && next.join("example.json").is_file());
    assert!(m.recipes().iter().all(|x| x.id != "musicgen-small"));
    assert_eq!(
        agent::state(&m.paths, "musicgen-small"),
        AgentState::NotWorkingYet { error: None }
    );

    agent::promote(&m.paths, "musicgen-small").unwrap();
    let listed = m.recipe("musicgen-small").expect("listed once promoted");
    assert_eq!(listed.source.as_deref(), Some("agent"));
    assert!(listed.dir.join("adapter.py").is_file());
    assert_eq!(
        agent::state(&m.paths, "musicgen-small"),
        AgentState::Working
    );
    assert_eq!(agent::state(&m.paths, "nothing-here"), AgentState::None);
}

// --- A scripted engine: plays nvidia-smi, uv and `python -m ovs_engine` (no Python, GPU or download) ---------------

/// (program, args, stdin) of one spawn.
type Call = (String, Vec<String>, String);
/// What the engine answers to `generate`/`smoke`: its JSON lines and exit code, from the job it got.
pub(crate) type Reply = Arc<dyn Fn(&str, &Value) -> (Vec<Value>, i32) + Send + Sync>;

pub(crate) struct ScriptedEngine {
    calls: Arc<Mutex<Vec<Call>>>,
    pub(crate) reply: Mutex<Reply>,
}

impl ScriptedEngine {
    pub(crate) fn new() -> Arc<ScriptedEngine> {
        Arc::new(ScriptedEngine {
            calls: Arc::default(),
            reply: Mutex::new(Arc::new(|_, _| (vec![json!({"result": {"ok": true}})], 0))),
        })
    }
    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
}

struct Done(Option<tokio::sync::oneshot::Receiver<i32>>);
impl ChildProc for Done {
    fn wait(&mut self) -> BoxFuture<'_, std::io::Result<Option<i32>>> {
        Box::pin(async move {
            let Some(r) = self.0.take() else {
                return Ok(Some(1));
            };
            Ok(Some(r.await.unwrap_or(1)))
        })
    }
    fn start_kill(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Spawner for ScriptedEngine {
    fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<Spawned> {
        let program = spec.program.to_string_lossy().to_string();
        let args: Vec<String> = spec
            .args
            .iter()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        let args = with_requirements(args);
        let (mut out_w, out_r) = tokio::io::duplex(1 << 16);
        let (in_w, mut in_r) = tokio::io::duplex(1 << 16);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let log = self.calls.clone();
        let reply = self.reply.lock().unwrap().clone();
        tokio::spawn(async move {
            let engine_cmd = args
                .iter()
                .find(|x| ["fetch", "generate", "smoke"].contains(&x.as_str()))
                .cloned();
            let mut stdin = String::new();
            if engine_cmd.is_some() {
                let _ = in_r.read_to_string(&mut stdin).await;
            }
            log.lock()
                .unwrap()
                .push((program.clone(), args.clone(), stdin.clone()));
            let mut lines: Vec<Value> = Vec::new();
            let code = if program == "nvidia-smi" {
                let _ = out_w.write_all(b"NVIDIA Test GPU, 24576\n").await;
                0
            } else if args.first().map(String::as_str) == Some("venv") {
                let env = PathBuf::from(args.last().unwrap());
                let py = if cfg!(windows) {
                    env.join("Scripts").join("python.exe")
                } else {
                    env.join("bin").join("python")
                };
                std::fs::create_dir_all(py.parent().unwrap()).unwrap();
                std::fs::write(&py, "").unwrap();
                0
            } else if args.first().map(String::as_str) == Some("pip") {
                0
            } else if engine_cmd.as_deref() == Some("fetch") {
                lines.push(json!({"message": "model files ready"}));
                0
            } else if let Some(cmd) = engine_cmd {
                let job: Value = serde_json::from_str(&stdin).unwrap_or(Value::Null);
                let (l, c) = reply(&cmd, &job);
                lines = l;
                c
            } else {
                1
            };
            for l in lines {
                let _ = out_w.write_all(format!("{l}\n").as_bytes()).await;
            }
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

/// A core whose models use the scripted engine (and `fetch` for Hugging Face), with uv "already downloaded".
pub(crate) async fn core_with(
    engine: Arc<ScriptedEngine>,
    fetch: Arc<dyn ovs_core::agent_install::Fetch>,
) -> (Core, Arc<Models>) {
    let (core, models, _secrets) = core_with_account(engine, fetch).await;
    (core, models)
}

/// [`core_with`], and the in-memory keychain the core uses (a Hugging Face account is stored there).
async fn core_with_account(
    engine: Arc<ScriptedEngine>,
    fetch: Arc<dyn ovs_core::agent_install::Fetch>,
) -> (Core, Arc<Models>, Arc<ovs_core::secrets::MemorySecrets>) {
    let home = Tmp::new("ovs-agent-home-");
    let shipped = home.path().join("shipped-recipes");
    std::fs::create_dir_all(&shipped).unwrap();
    let models = Arc::new(crate::common::models(
        shipped,
        PathBuf::from("engine"),
        home.path().to_path_buf(),
        engine,
        fetch,
        None,
    ));
    let uv = models.paths.uv();
    std::fs::create_dir_all(uv.parent().unwrap()).unwrap();
    std::fs::write(&uv, "").unwrap();
    let secrets = Arc::new(ovs_core::secrets::MemorySecrets::default());
    let core = Core::boot_with(Boot {
        home: Some(home),
        models: Some(models.clone()),
        secrets: Some(secrets.clone()),
        ..Default::default()
    })
    .await;
    (core, models, secrets)
}

pub(crate) async fn job_done(core: &Core, id: &str) -> Value {
    // OVS's own tries draw many pictures, which an unoptimised build does slowly.
    for _ in 0..12_000 {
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

/// A working agent model on disk (as after a try that worked).
fn working(models: &Models, r: Value) {
    let rec = agent::check(&submitted(r, ADAPTER), &[]).unwrap();
    agent::save_next(&models.paths, &rec, ADAPTER, &example()).unwrap();
    agent::promote(&models.paths, &rec.id).unwrap();
}

fn python_of(env: &std::path::Path) -> String {
    let py = if cfg!(windows) {
        env.join("Scripts").join("python.exe")
    } else {
        env.join("bin").join("python")
    };
    py.to_string_lossy().to_string()
}

/// A model an agent makes names its packages as PyPI does: no web address, git source, path or file, which nobody
/// checks (the user's yes shows a name). A family's packages have the same rule.
#[test]
fn an_agent_models_packages_come_from_pypi_by_name() {
    let with = |p: &str| {
        let mut r = recipe("musicgen-small");
        r["python"]["packages"] = json!([p]);
        agent::check(&submitted(r, ADAPTER), &[])
    };
    for bad in [
        "https://example.com/numpy-1.26.0-cp312-win_amd64.whl",
        "git+https://github.com/acme/model@v1",
        "model @ git+https://github.com/acme/model@0123456789abcdef0123456789abcdef01234567",
        "model @ https://example.com/model.whl",
        "model @ file:///C:/model",
        "./model",
        "C:/model.whl",
        r"\\server\share\model.whl",
        "model.tar.gz",
        "model>=1 --index-url https://example.com",
        "model ; python_version > '3'",
        "-r list.txt",
        "",
    ] {
        let e = with(bad).unwrap_err();
        assert!(e.contains("recipe.python.packages"), "{bad}: {e}");
    }
    assert!(
        with("model @ git+https://github.com/a/b")
            .unwrap_err()
            .contains("adapter.py")
    );
    for good in [
        "numpy",
        "numpy>=2.3",
        "transformers==5.27.1",
        "opencv-python-headless >=4.8, <5",
        "moshi[audio]~=0.2",
    ] {
        with(good).unwrap_or_else(|e| panic!("{good}: {e}"));
    }
    // PyTorch's version goes into the same command.
    let mut r = recipe("musicgen-small");
    r["vramGbOn"] = json!({"macos": 8});
    let e = agent::check(&submitted(r.clone(), ADAPTER), &[]).unwrap_err();
    assert!(e.contains("recipe.vramGbOn") && e.contains("mac"), "{e}");
    r.as_object_mut().unwrap().remove("vramGbOn");
    r["python"]["torchVersion"] = json!("2.5 @ https://example.com/torch.whl");
    let e = agent::check(&submitted(r, ADAPTER), &[]).unwrap_err();
    assert!(e.contains("torchVersion"), "{e}");
}

/// Its packages go into its own environment, never the shared one; PyTorch as the recipe asks.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_model_installs_into_its_own_environment() {
    let engine = ScriptedEngine::new();
    let (core, models) =
        core_with(engine.clone(), Arc::new(ovs_core::agent_install::HttpFetch)).await;
    let mut pinned = recipe("musicgen-small");
    pinned["python"]["torchVersion"] = json!("2.5.1");
    working(&models, pinned);
    let mut no_torch = recipe("tts-onnx");
    no_torch["python"] = json!({"packages": ["onnxruntime"], "torch": false});
    working(&models, no_torch);

    for id in ["musicgen-small", "tts-onnx"] {
        let r = core
            .post(&format!("/api/models/{id}/install"), json!({}))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        let j = job_done(&core, r.json()["id"].as_str().unwrap()).await;
        assert_eq!(j["state"], "done", "{j}");
    }
    let calls = engine.calls();
    let own = models.paths.home.join("envs").join("musicgen-small");
    let own_py = python_of(&own);
    let shared_py = models.paths.python().to_string_lossy().to_string();
    let venvs: Vec<&String> = calls
        .iter()
        .filter(|c| c.1.first().map(String::as_str) == Some("venv"))
        .map(|c| c.1.last().unwrap())
        .collect();
    assert!(venvs.iter().any(|v| PathBuf::from(v) == own), "{venvs:?}");
    let pips: Vec<&Vec<String>> = calls
        .iter()
        .filter(|c| c.1.first().map(String::as_str) == Some("pip"))
        .map(|c| &c.1)
        .collect();
    assert!(
        pips.iter().all(|a| !a.contains(&shared_py)),
        "nothing goes into the shared env: {pips:?}"
    );
    let torch = pips
        .iter()
        .find(|a| a.contains(&own_py) && a.iter().any(|x| x.starts_with("torch")))
        .expect("torch for musicgen");
    assert!(torch.contains(&"torchvision".to_string()), "{torch:?}");
    assert!(
        torch.contains(&"torch==2.5.1".to_string())
            && torch.iter().any(|x| x.contains("download.pytorch.org")),
        "{torch:?}"
    );
    assert!(
        pips.iter()
            .any(|a| a.contains(&own_py) && a.contains(&"scipy".to_string())),
        "{pips:?}"
    );
    // The model's own packages choose huggingface_hub's version (transformers 4 needs one below 1.0); OVS asks only for
    // what its file fetching needs.
    let hub = pips
        .iter()
        .find(|a| a.contains(&own_py) && a.iter().any(|x| x.starts_with("huggingface_hub")))
        .expect("huggingface_hub for the model");
    assert!(
        hub.contains(&"huggingface_hub>=0.23".to_string()),
        "{hub:?}"
    );
    let tts_py = python_of(&models.paths.home.join("envs").join("tts-onnx"));
    assert!(
        !pips
            .iter()
            .any(|a| a.contains(&tts_py) && a.iter().any(|x| x.starts_with("torch"))),
        "no torch when the recipe says so: {pips:?}"
    );
}

/// Remove takes the model's environment and folder with it.
#[tokio::test(flavor = "multi_thread")]
async fn removing_an_agent_model_deletes_its_environment_and_folder() {
    let engine = ScriptedEngine::new();
    let (core, models) =
        core_with(engine.clone(), Arc::new(ovs_core::agent_install::HttpFetch)).await;
    working(&models, recipe("musicgen-small"));
    let r = core
        .post("/api/models/musicgen-small/install", json!({}))
        .await;
    job_done(&core, r.json()["id"].as_str().unwrap()).await;
    let env = models.paths.home.join("envs").join("musicgen-small");
    assert!(env.is_dir());
    let r = core.api("DELETE", "/api/models/musicgen-small", None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(!env.exists(), "env left behind");
    assert!(
        !models.paths.agent_models().join("musicgen-small").exists(),
        "folder left behind"
    );
    assert!(models.recipe("musicgen-small").is_none());
}

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

/// Runs of an agent-made model are offline and told which files (repository at its pinned commit) it may use;
/// OVS's own recipes run as before.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_model_runs_offline_with_its_files_named() {
    let engine = ScriptedEngine::new();
    *engine.reply.lock().unwrap() = Arc::new(|_, _| (vec![json!({"error": "stop here"})], 1));
    let (core, models) =
        core_with(engine.clone(), Arc::new(ovs_core::agent_install::HttpFetch)).await;
    let mut r = recipe("musicgen-small");
    r["files"] =
        json!([{ "repo": "facebook/musicgen-small", "allow": ["*.safetensors"], "revision": SHA }]);
    working(&models, r);
    let rec = models.recipe("musicgen-small").unwrap();
    let job =
        ovs_core::models::generate::engine_job(&rec, &example(), std::path::Path::new("C:/out"));
    assert_eq!(job["offline"], true, "{job}");
    assert_eq!(
        job["modelFiles"],
        json!({ "facebook/musicgen-small": SHA }),
        "{job}"
    );
    let mut shipped = rec.clone();
    shipped.source = None;
    let job = ovs_core::models::generate::engine_job(
        &shipped,
        &example(),
        std::path::Path::new("C:/out"),
    );
    assert!(
        job.get("offline").is_none() && job.get("modelFiles").is_none(),
        "{job}"
    );

    // And a real generation hands the engine that job.
    let i = core
        .post("/api/models/musicgen-small/install", json!({}))
        .await;
    let ij = job_done(&core, i.json()["id"].as_str().unwrap()).await;
    assert_eq!(ij["state"], "done", "{ij}");
    let dir = core.tmp.path().join("proj");
    core.post(
        "/api/project/create",
        json!({"dir": dir.to_string_lossy(), "name": "P"}),
    )
    .await;
    let g = core
        .post(
            "/api/generate",
            json!({"model": "musicgen-small", "inputs": {"prompt": "calm piano"}}),
        )
        .await;
    assert_eq!(g.status, 200, "{}", g.text());
    job_done(&core, g.json()["id"].as_str().unwrap()).await;
    let sent = engine
        .calls()
        .into_iter()
        .find(|c| c.1.iter().any(|a| a == "generate"))
        .expect("a generate run");
    let sent: Value = serde_json::from_str(&sent.2).unwrap();
    assert_eq!(sent["offline"], true, "{sent}");
    assert!(
        sent["modelFiles"]["facebook/musicgen-small"].is_string(),
        "{sent}"
    );
}

/// A 0.5 s 440 Hz mono 16-bit WAV.
fn tone_wav(path: &std::path::Path) {
    let rate = 8000u32;
    let n = rate / 2;
    let mut data = Vec::with_capacity(n as usize * 2);
    for i in 0..n {
        let s = ((i as f64) * 440.0 * std::f64::consts::TAU / rate as f64).sin() * 12000.0;
        data.extend_from_slice(&(s as i16).to_le_bytes());
    }
    let mut w = Vec::new();
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(data.len() as u32).to_le_bytes());
    w.extend_from_slice(&data);
    std::fs::write(path, w).unwrap();
}

/// What a model makes as audio comes in as audio assets (music, voice), ready for an audio track.
#[tokio::test(flavor = "multi_thread")]
async fn an_audio_result_is_imported_as_audio_assets() {
    let engine = ScriptedEngine::new();
    *engine.reply.lock().unwrap() = Arc::new(|_, job| {
        let out = PathBuf::from(job["out"].as_str().unwrap());
        tone_wav(&out.join("music.wav"));
        (
            vec![json!({"result": {"kind": "audio", "files": ["music.wav"]}})],
            0,
        )
    });
    let (core, models) =
        core_with(engine.clone(), Arc::new(ovs_core::agent_install::HttpFetch)).await;
    working(&models, recipe("musicgen-small"));
    let i = core
        .post("/api/models/musicgen-small/install", json!({}))
        .await;
    assert_eq!(
        job_done(&core, i.json()["id"].as_str().unwrap()).await["state"],
        "done"
    );
    let dir = core.tmp.path().join("proj");
    core.post(
        "/api/project/create",
        json!({"dir": dir.to_string_lossy(), "name": "P"}),
    )
    .await;
    let g = core
        .post(
            "/api/generate",
            json!({"model": "musicgen-small", "inputs": {"prompt": "calm piano"}}),
        )
        .await;
    assert_eq!(g.status, 200, "{}", g.text());
    let j = job_done(&core, g.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let ids: Vec<String> = j["result"]["assets"]
        .as_array()
        .expect("assets")
        .iter()
        .map(|a| {
            a.as_str()
                .map(str::to_string)
                .unwrap_or_else(|| a["id"].as_str().unwrap().to_string())
        })
        .collect();
    assert_eq!(ids.len(), 1, "{j}");
    let p = core.get("/api/project").await.json();
    assert_eq!(p["project"]["assets"][&ids[0]]["kind"], "audio", "{p}");
}

// --- write_model: the user's yes, install, a judged try (Task 5) ------------------------------------------------

/// Hugging Face for these tests: musicgen-small (non-commercial licence, a 2 GB model and a 10 GB extra) and a gated
/// repository.
pub(crate) struct Hub;
/// The commit musicgen-small is at (tests move it on to play a repository that changed upstream).
static HUB_SHA: Mutex<Option<String>> = Mutex::new(None);
impl ovs_core::agent_install::Fetch for Hub {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        let sha = HUB_SHA
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| SHA.to_string());
        let v = if url.contains("api/models/facebook/moving-repo") {
            json!({ "id": "facebook/moving-repo", "sha": sha, "gated": false, "cardData": { "license": "mit" },
                    "siblings": [{ "rfilename": "model.safetensors", "size": 1_000_000_000u64 }] })
        } else if url.contains("api/models/facebook/musicgen-small") {
            json!({
                "id": "facebook/musicgen-small", "sha": SHA, "gated": false,
                "cardData": { "license": "cc-by-nc-4.0" },
                "siblings": [
                    { "rfilename": "config.json", "size": 1000 },
                    { "rfilename": "model.safetensors", "size": 2_000_000_000u64 },
                    { "rfilename": "extra/big.bin", "size": 10_000_000_000u64 }
                ]
            })
        } else if url.contains("api/models/meta/gated-music") {
            json!({ "id": "meta/gated-music", "sha": SHA, "gated": "manual", "siblings": [{ "rfilename": "model.safetensors", "size": 1_000_000_000u64 }] })
        } else {
            return Err(std::io::Error::other(format!("no canned answer for {url}")));
        };
        Ok(serde_json::to_vec(&v).unwrap())
    }
    /// The gated repository answers the user's token like the open ones.
    fn get_bearer(&self, url: &str, _token: &str) -> std::io::Result<Vec<u8>> {
        self.get(url)
    }
    fn head_bearer(&self, _url: &str, _token: &str) -> std::io::Result<u16> {
        Ok(302)
    }
}

pub(crate) fn agent_actor() -> Value {
    json!({ "kind": "agent", "name": "claude-test" })
}

fn write_model_body(r: Value, adapter: &str) -> Value {
    json!({ "recipe": r, "adapter": adapter, "example": example(), "notes": { "leavesOut": [] }, "actor": agent_actor() })
}

/// The engine makes a real 0.5 s tone for every run.
fn makes_a_tone(engine: &ScriptedEngine) {
    *engine.reply.lock().unwrap() = Arc::new(|_, job| {
        let out = PathBuf::from(job["out"].as_str().unwrap());
        std::fs::create_dir_all(&out).unwrap();
        tone_wav(&out.join("music.wav"));
        (
            vec![json!({"result": {"kind": "audio", "files": ["music.wav"]}})],
            0,
        )
    });
}

pub(crate) async fn approve_first(core: &Core) -> Value {
    let list = core.get("/api/models/approvals").await.json();
    let id = list["approvals"][0]["id"]
        .as_str()
        .expect("an approval")
        .to_string();
    let r = core
        .post(
            &format!("/api/models/approvals/{id}"),
            json!({ "approve": true }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    job_done(core, r.json()["id"].as_str().unwrap()).await
}

/// What its makers say comes with the model: kept while the user is asked, shown with it before it works, and a wrong one
/// stops everything before the user is asked.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_is_written_with_its_notes() {
    let engine = ScriptedEngine::new();
    makes_a_tone(&engine);
    let (core, _models) = core_with(engine.clone(), Arc::new(Hub)).await;
    let mut body = write_model_body(recipe("musicgen-small"), ADAPTER);
    body["notes"] = json!({ "examples": [{ "inputs": { "nosuch": 1 } }], "leavesOut": [] });
    let r = core.post("/api/models/agent", body.clone()).await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.text().contains("nosuch"), "{}", r.text());
    let none = core.get("/api/models/approvals").await.json();
    assert_eq!(none["approvals"], json!([]));

    let notes = json!({
        "examples": [{ "inputs": example(), "source": "https://example.com/card" }],
        "weaknesses": ["No singing."],
        "leavesOut": ["A melody to follow: out of memory here."],
    });
    body["notes"] = notes.clone();
    let r = core.post("/api/models/agent", body).await;
    assert_eq!(r.json()["error"]["code"], "NeedsApproval", "{}", r.text());
    let j = approve_first(&core).await;
    assert_eq!(j["state"], "done", "{j}");
    let all = core.get("/api/models").await.json();
    let list = all["models"].as_array().unwrap();
    let m = list.iter().find(|m| m["id"] == "musicgen-small").unwrap();
    let mut saved = m["notes"].clone();
    // The fake Hugging Face has no model card to give: nobody read it.
    assert!(saved["checked"].is_object(), "{m}");
    saved.as_object_mut().unwrap().remove("checked");
    assert_eq!(saved, notes, "{m}");
}

/// A new model says what its connection leaves out (the makers' inputs nobody can use then), `[]` when nothing; the
/// library shows it. Without that nothing starts and nobody is asked; a fix of the same model need not say it again.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_model_says_what_its_connection_leaves_out() {
    let engine = ScriptedEngine::new();
    makes_a_tone(&engine);
    let (core, _models) = core_with(engine.clone(), Arc::new(Hub)).await;
    let mut body = write_model_body(recipe("musicgen-small"), ADAPTER);
    for notes in [
        Value::Null,
        json!("Short prompts."),
        json!({ "weaknesses": ["No singing."] }),
        json!({ "leavesOut": null }),
    ] {
        body["notes"] = notes;
        let r = core.post("/api/models/agent", body.clone()).await;
        assert_eq!(r.status, 400, "{}", r.text());
        assert!(r.text().contains("notes.leavesOut"), "{}", r.text());
    }
    let none = core.get("/api/models/approvals").await.json();
    assert_eq!(none["approvals"], json!([]));

    let out = "A melody to follow: out of memory here.";
    body["notes"] = json!({ "leavesOut": [out] });
    let r = core.post("/api/models/agent", body.clone()).await;
    assert_eq!(r.json()["error"]["code"], "NeedsApproval", "{}", r.text());
    assert_eq!(approve_first(&core).await["state"], "done");
    let store = core.get("/api/models/store").await.json();
    let cards = store["cards"].as_array().unwrap();
    let card = cards.iter().find(|c| c["id"] == "musicgen-small").unwrap();
    assert_eq!(card["leavesOut"], json!([out]), "{card}");

    // A change of the one that works.
    body.as_object_mut().unwrap().remove("notes");
    body["adapter"] = json!(format!("{ADAPTER}# mended\n"));
    let r = core.post("/api/models/agent", body).await;
    assert_eq!(r.json()["error"]["code"], "NeedsApproval", "{}", r.text());
}

/// With "install without asking" on, a written model installs and is tried at once, its notes kept.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_agent_model_installs_at_once_when_the_user_lets_agents_install() {
    let engine = ScriptedEngine::new();
    makes_a_tone(&engine);
    let (core, _models) = core_with(engine.clone(), Arc::new(Hub)).await;
    let_agents_install(&core).await;
    let mut body = write_model_body(recipe("musicgen-small"), ADAPTER);
    body["notes"] = json!({ "weaknesses": ["No singing."], "leavesOut": [] });
    let r = core.post("/api/models/agent", body).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = job_done(&core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let none = core.get("/api/models/approvals").await.json();
    assert_eq!(none["approvals"], json!([]));
    let all = core.get("/api/models").await.json();
    let list = all["models"].as_array().unwrap();
    let m = list.iter().find(|m| m["id"] == "musicgen-small").unwrap();
    assert_eq!(m["notes"]["weaknesses"], json!(["No singing."]), "{m}");
}

/// From write_model to a model like any other: the user is asked first, with what will download; then OVS
/// installs it, tries it once and lists it.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_agent_model_waits_for_the_user_then_installs_and_tries() {
    let engine = ScriptedEngine::new();
    makes_a_tone(&engine);
    let (core, models) = core_with(engine.clone(), Arc::new(Hub)).await;
    let r = core
        .post(
            "/api/models/agent",
            write_model_body(recipe("musicgen-small"), ADAPTER),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "NeedsApproval", "{}", r.text());
    let msg = r.json()["error"]["message"].as_str().unwrap().to_string();
    assert!(!msg.contains("  "), "{msg}");
    assert!(
        engine
            .calls()
            .iter()
            .all(|c| c.1.first().map(String::as_str) != Some("pip")),
        "nothing installs before the yes"
    );

    let list = core.get("/api/models/approvals").await.json();
    let a = &list["approvals"][0];
    assert_eq!(a["kind"], "agentModel", "{a}");
    assert_eq!(a["client"], "claude-test");
    let req = &a["agent"];
    assert_eq!(
        req["license"], "cc-by-nc-4.0",
        "the licence is read from Hugging Face: {req}"
    );
    assert_eq!(req["commercial"], false);
    assert_eq!(req["adapter"], ADAPTER);
    assert_eq!(req["packages"], json!(["transformers>=4.40", "scipy"]));
    let files: Vec<&str> = req["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(files, ["config.json", "model.safetensors"], "{req}");
    // The model files (2.0 GB) and the packages for its new environment, PyTorch among them.
    fetches(req, 2.0);

    let j = approve_first(&core).await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(j["result"]["works"], true, "{j}");
    assert_eq!(j["result"]["output"]["kind"], "audio", "{j}");
    // The file it names is where it is now (the version moved from next/ to working/).
    let file = j["result"]["output"]["files"][0]["file"].as_str().unwrap();
    assert!(std::path::Path::new(file).is_file(), "{file}");
    assert!(
        (j["result"]["output"]["seconds"].as_f64().unwrap() - 0.5).abs() < 0.05,
        "{j}"
    );
    let listed = models
        .recipe("musicgen-small")
        .expect("listed once it works");
    assert_eq!(listed.source.as_deref(), Some("agent"));
    assert_eq!(listed.license, "cc-by-nc-4.0");
    assert!(models.installed("musicgen-small"));
    // Its runs use the files at the commit the user allowed.
    assert_eq!(listed.files[0].revision.as_deref(), Some(SHA));
    // It worked here, so it is known to work on this PC's platform (an NVIDIA GPU in this test).
    let here = format!("{}-nvidia", crate::common::nvidia_pc().os);
    assert_eq!(
        listed.platforms.get(&here).map(String::as_str),
        Some("works"),
        "{:?}",
        listed.platforms
    );
    let all = core.get("/api/models").await.json();
    assert!(
        all["models"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == "musicgen-small" && m["source"] == "agent"),
        "{all}"
    );
}

/// While a model is being made, a fix that downloads nothing new goes straight to a try; once it works, any change asks
/// the user again (spec: "Once it works, any change asks again"); a bigger download always asks, with the new total.
#[tokio::test(flavor = "multi_thread")]
async fn a_fix_with_the_same_download_does_not_ask_again_but_a_bigger_one_does() {
    let engine = ScriptedEngine::new();
    *engine.reply.lock().unwrap() = Arc::new(|_, _| (vec![json!({"error": "first try fails"})], 1));
    let (core, _models) = core_with(engine.clone(), Arc::new(Hub)).await;
    core.post(
        "/api/models/agent",
        write_model_body(recipe("musicgen-small"), ADAPTER),
    )
    .await;
    assert_eq!(approve_first(&core).await["result"]["works"], false);

    makes_a_tone(&engine);
    let fixed = format!("{ADAPTER}# a fix\n");
    let r = core
        .post(
            "/api/models/agent",
            write_model_body(recipe("musicgen-small"), &fixed),
        )
        .await;
    assert_eq!(r.status, 200, "a fix while it is being made: {}", r.text());
    assert_eq!(
        job_done(&core, r.json()["id"].as_str().unwrap()).await["result"]["works"],
        true
    );

    let changed = format!("{ADAPTER}# a change after it works\n");
    let r = core
        .post(
            "/api/models/agent",
            write_model_body(recipe("musicgen-small"), &changed),
        )
        .await;
    assert_eq!(
        r.status,
        409,
        "a change to a working model asks again: {}",
        r.text()
    );
    assert_eq!(r.json()["error"]["code"], "NeedsApproval");

    let mut more = recipe("musicgen-small");
    more["files"][0]["allow"] = json!(["*.json", "*.safetensors", "extra/*"]);
    let r = core
        .post("/api/models/agent", write_model_body(more, ADAPTER))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let a = core.get("/api/models/approvals").await.json();
    fetches(&a["approvals"][0]["agent"], 12.0);
}

/// A version that fails its try is "not working yet"; the version that worked stays in use, its code and its
/// environment (the new one installs beside it).
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_try_is_not_working_yet_and_keeps_the_working_version() {
    let engine = ScriptedEngine::new();
    makes_a_tone(&engine);
    let (core, models) = core_with(engine.clone(), Arc::new(Hub)).await;
    core.post(
        "/api/models/agent",
        write_model_body(recipe("musicgen-small"), ADAPTER),
    )
    .await;
    assert_eq!(approve_first(&core).await["result"]["works"], true);
    let env = models.paths.model_env("musicgen-small");
    let calls_before = engine.calls().len();

    *engine.reply.lock().unwrap() =
        Arc::new(|_, _| (vec![json!({"error": "boom: no module named scipy"})], 1));
    let broken = format!("{ADAPTER}# v2\n");
    let r = core
        .post(
            "/api/models/agent",
            write_model_body(recipe("musicgen-small"), &broken),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let j = approve_first(&core).await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(j["result"]["works"], false, "{j}");
    assert!(
        j["result"]["error"]
            .as_str()
            .unwrap()
            .contains("no module named scipy"),
        "{j}"
    );
    let running = std::fs::read_to_string(
        models
            .recipe("musicgen-small")
            .unwrap()
            .dir
            .join("adapter.py"),
    )
    .unwrap();
    assert_eq!(running, ADAPTER, "the working version stays");
    assert_eq!(
        agent::state(&models.paths, "musicgen-small"),
        AgentState::Working
    );
    let next_error = std::fs::read_to_string(
        models
            .paths
            .agent_models()
            .join("musicgen-small")
            .join("next")
            .join("last-error.txt"),
    )
    .unwrap();
    assert!(next_error.contains("no module named scipy"));
    // v2's packages went into an environment beside the working one, never into it.
    let env_py = python_of(&env);
    let v2_pips: Vec<Vec<String>> = engine.calls()[calls_before..]
        .iter()
        .filter(|c| c.1.first().map(String::as_str) == Some("pip"))
        .map(|c| c.1.clone())
        .collect();
    assert!(!v2_pips.is_empty());
    assert!(v2_pips.iter().all(|a| !a.contains(&env_py)), "{v2_pips:?}");
    assert!(models.installed("musicgen-small"));
}

/// "It works" means real output of the declared kind: not missing, not empty, not another kind, not silent.
#[tokio::test(flavor = "multi_thread")]
async fn judge_refuses_wrong_kind_empty_and_silent_output() {
    let tmp = Tmp::new("ovs-judge-");
    let tone = tmp.path().join("tone.wav");
    tone_wav(&tone);
    let ok = agent::judge("audio", std::slice::from_ref(&tone))
        .await
        .unwrap();
    assert_eq!(ok["kind"], "audio");
    assert!(
        agent::judge("audio", &[])
            .await
            .unwrap_err()
            .contains("no files")
    );
    let empty = tmp.path().join("empty.wav");
    std::fs::write(&empty, b"").unwrap();
    assert!(
        agent::judge("audio", &[empty])
            .await
            .unwrap_err()
            .contains("empty")
    );
    assert!(
        agent::judge("image", std::slice::from_ref(&tone))
            .await
            .unwrap_err()
            .contains("not an image")
    );
    // Silence: a WAV of zeros.
    let silent = tmp.path().join("silent.wav");
    tone_wav(&silent);
    let mut bytes = std::fs::read(&silent).unwrap();
    for b in bytes.iter_mut().skip(44) {
        *b = 0;
    }
    std::fs::write(&silent, bytes).unwrap();
    assert!(
        agent::judge("audio", &[silent])
            .await
            .unwrap_err()
            .contains("silent")
    );
}

/// After Stop the agent cannot make models either, and a repository that needs an account is refused.
#[tokio::test(flavor = "multi_thread")]
async fn write_model_is_refused_after_stop_and_for_gated_repos() {
    let engine = ScriptedEngine::new();
    let (core, _models) = core_with(engine.clone(), Arc::new(Hub)).await;
    let dir = core.tmp.path().join("proj");
    core.post(
        "/api/project/create",
        json!({"dir": dir.to_string_lossy(), "name": "P"}),
    )
    .await;
    let mut gated = recipe("gated-music");
    gated["files"] = json!([{ "repo": "meta/gated-music" }]);
    let r = core
        .post("/api/models/agent", write_model_body(gated, ADAPTER))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "NeedsAccount", "{}", r.text());

    assert_eq!(
        core.post("/api/agent-work/stop", json!({})).await.status,
        200
    );
    let r = core
        .post(
            "/api/models/agent",
            write_model_body(recipe("musicgen-small"), ADAPTER),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "Stopped", "{}", r.text());
}

/// With the user's Hugging Face account connected, a gated repository is read like any other: the agent's model
/// waits for the user's yes, and the notice lists the gated files.
#[tokio::test(flavor = "multi_thread")]
async fn write_model_of_a_gated_repo_works_when_connected() {
    let engine = ScriptedEngine::new();
    let (core, _models, secrets) = core_with_account(engine.clone(), Arc::new(Hub)).await;
    let dir = core.tmp.path().join("proj");
    core.post(
        "/api/project/create",
        json!({"dir": dir.to_string_lossy(), "name": "P"}),
    )
    .await;
    let mut gated = recipe("gated-music");
    gated["files"] = json!([{ "repo": "meta/gated-music" }]);
    // Without the account: how to connect it.
    let r = core
        .post(
            "/api/models/agent",
            write_model_body(gated.clone(), ADAPTER),
        )
        .await;
    let e = &r.json()["error"];
    assert_eq!((r.status, e["code"].as_str()), (409, Some("NeedsAccount")));
    assert_eq!(e["url"], "https://huggingface.co/meta/gated-music");
    assert_eq!(e["settings"], "accounts");
    ovs_core::secrets::write_hf(
        &*secrets,
        &ovs_core::secrets::HfCredential::pasted("hf_test_token"),
    )
    .unwrap();
    let r = core
        .post("/api/models/agent", write_model_body(gated, ADAPTER))
        .await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("NeedsApproval")),
        "{}",
        r.text()
    );
    let list = core.get("/api/models/approvals").await.json();
    let files = &list["approvals"][0]["agent"]["files"];
    assert_eq!(files[0]["repo"], "meta/gated-music", "{files}");
}

/// write_model again while its install-and-try runs answers with that job; it starts no second one.
#[tokio::test(flavor = "multi_thread")]
async fn write_model_while_its_try_runs_answers_with_that_job() {
    let engine = ScriptedEngine::new();
    *engine.reply.lock().unwrap() = Arc::new(|_, job| {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let out = PathBuf::from(job["out"].as_str().unwrap());
        tone_wav(&out.join("music.wav"));
        (
            vec![json!({"result": {"kind": "audio", "files": ["music.wav"]}})],
            0,
        )
    });
    let (core, _models) = core_with(engine.clone(), Arc::new(Hub)).await;
    core.post(
        "/api/models/agent",
        write_model_body(recipe("musicgen-small"), ADAPTER),
    )
    .await;
    let list = core.get("/api/models/approvals").await.json();
    let aid = list["approvals"][0]["id"].as_str().unwrap().to_string();
    let first = core
        .post(
            &format!("/api/models/approvals/{aid}"),
            json!({ "approve": true }),
        )
        .await
        .json();
    let again = core
        .post(
            "/api/models/agent",
            write_model_body(recipe("musicgen-small"), &format!("{ADAPTER}# again\n")),
        )
        .await;
    assert_eq!(again.status, 200, "{}", again.text());
    assert_eq!(
        again.json()["id"],
        first["id"],
        "the running job, not a second one"
    );
    assert_eq!(
        job_done(&core, first["id"].as_str().unwrap()).await["result"]["works"],
        true
    );
}

/// Settings › Models: an agent-made model is marked as one (never "verified"); one that has not worked yet is listed
/// with its error, and Remove clears it even though it never installed.
#[tokio::test(flavor = "multi_thread")]
async fn the_store_shows_agent_models_and_one_not_working_yet_can_be_removed() {
    let engine = ScriptedEngine::new();
    makes_a_tone(&engine);
    let (core, models) = core_with(engine.clone(), Arc::new(Hub)).await;
    core.post(
        "/api/models/agent",
        write_model_body(recipe("musicgen-small"), ADAPTER),
    )
    .await;
    assert_eq!(approve_first(&core).await["result"]["works"], true);

    *engine.reply.lock().unwrap() = Arc::new(|_, _| (vec![json!({"error": "boom"})], 1));
    let mut other = recipe("voice-model");
    other["name"] = json!("Voice model");
    core.post("/api/models/agent", write_model_body(other, ADAPTER))
        .await;
    let j = approve_first(&core).await;
    assert_eq!(j["result"]["works"], false, "{j}");

    let store = core.get("/api/models/store?source=installed").await.json();
    let cards = store["cards"].as_array().unwrap();
    let music = cards
        .iter()
        .find(|c| c["id"] == "musicgen-small")
        .expect("the working one");
    assert_eq!(music["source"], "agent", "{music}");
    assert_eq!(music["agentState"], "working", "{music}");
    let voice = cards
        .iter()
        .find(|c| c["id"] == "voice-model")
        .expect("the one not working yet");
    assert_eq!(voice["agentState"], "notWorkingYet", "{voice}");
    assert!(
        voice["agentError"].as_str().unwrap().contains("boom"),
        "{voice}"
    );

    let all = core.get("/api/models").await.json();
    let v = all["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == "voice-model")
        .expect("listed for agents too");
    assert_eq!(v["agentState"], "notWorkingYet", "{v}");
    assert_eq!(v["source"], "agent", "{v}");
    assert!(v["agentError"].as_str().unwrap().contains("boom"), "{v}");
    let r = core.api("DELETE", "/api/models/voice-model", None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(!models.paths.agent_models().join("voice-model").exists());
    assert!(!models.paths.model_env("voice-model").exists());
}

/// Removing a model that never worked also gives back what it downloaded (no other model uses those files).
#[tokio::test(flavor = "multi_thread")]
async fn removing_a_model_that_never_worked_drops_its_downloads() {
    let engine = ScriptedEngine::new();
    *engine.reply.lock().unwrap() = Arc::new(|_, _| (vec![json!({"error": "boom"})], 1));
    let (core, models) = core_with(engine.clone(), Arc::new(Hub)).await;
    core.post(
        "/api/models/agent",
        write_model_body(recipe("musicgen-small"), ADAPTER),
    )
    .await;
    assert_eq!(approve_first(&core).await["result"]["works"], false);
    // What the fetch left in the Hugging Face cache.
    let cache = models
        .paths
        .models()
        .join("hf")
        .join("hub")
        .join("models--facebook--musicgen-small");
    std::fs::create_dir_all(cache.join("blobs")).unwrap();
    std::fs::write(cache.join("blobs").join("x"), b"weights").unwrap();
    let r = core.api("DELETE", "/api/models/musicgen-small", None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(!cache.exists(), "its downloads stay behind");
    assert!(!models.paths.model_env("musicgen-small").exists());
}

/// "Already being tried" is about the model (its id), not its name: another model with the same name gets its own
/// request, and a resubmission while busy is told it was not taken.
#[tokio::test(flavor = "multi_thread")]
async fn the_busy_check_uses_the_model_id() {
    let engine = ScriptedEngine::new();
    *engine.reply.lock().unwrap() = Arc::new(|_, job| {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let out = PathBuf::from(job["out"].as_str().unwrap());
        tone_wav(&out.join("music.wav"));
        (
            vec![json!({"result": {"kind": "audio", "files": ["music.wav"]}})],
            0,
        )
    });
    let (core, _models) = core_with(engine.clone(), Arc::new(Hub)).await;
    let mut a = recipe("music-a");
    a["name"] = json!("MusicGen");
    core.post("/api/models/agent", write_model_body(a.clone(), ADAPTER))
        .await;
    let list = core.get("/api/models/approvals").await.json();
    let aid = list["approvals"][0]["id"].as_str().unwrap().to_string();
    let first = core
        .post(
            &format!("/api/models/approvals/{aid}"),
            json!({ "approve": true }),
        )
        .await
        .json();

    let mut b = recipe("music-b");
    b["name"] = json!("MusicGen");
    let r = core
        .post("/api/models/agent", write_model_body(b, ADAPTER))
        .await;
    assert_eq!(r.status, 409, "model b is its own request: {}", r.text());

    a["name"] = json!("MusicGen renamed");
    let r = core
        .post(
            "/api/models/agent",
            write_model_body(a, &format!("{ADAPTER}# again\n")),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["id"], first["id"], "the running job of music-a");
    assert!(
        r.json()["note"]
            .as_str()
            .unwrap_or_default()
            .contains("not saved"),
        "{}",
        r.text()
    );
    assert_eq!(
        job_done(&core, first["id"].as_str().unwrap()).await["result"]["works"],
        true
    );
}

/// Before a model has worked, a repository that moved on upstream is a bigger download: the user is asked again.
#[tokio::test(flavor = "multi_thread")]
async fn a_repository_that_changed_upstream_asks_again() {
    let engine = ScriptedEngine::new();
    *engine.reply.lock().unwrap() = Arc::new(|_, _| (vec![json!({"error": "first try fails"})], 1));
    let (core, models) = core_with(engine.clone(), Arc::new(Hub)).await;
    // Its own repository: the commit it moves to is seen by no other test.
    let mut moving = recipe("moved-repo");
    moving["files"] = json!([{ "repo": "facebook/moving-repo", "allow": ["*.safetensors"] }]);
    core.post(
        "/api/models/agent",
        write_model_body(moving.clone(), ADAPTER),
    )
    .await;
    assert_eq!(approve_first(&core).await["result"]["works"], false);
    *HUB_SHA.lock().unwrap() = Some("fedcba9876543210fedcba9876543210fedcba98".into());
    // Days later (OVS keeps a repository's answer for a few minutes).
    models.forget_hub_cache();
    let r = core
        .post("/api/models/agent", write_model_body(moving, ADAPTER))
        .await;
    *HUB_SHA.lock().unwrap() = None;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "NeedsApproval");
}

/// The approval counts PyTorch for a new environment; a model with no repository is not called commercial.
#[tokio::test(flavor = "multi_thread")]
async fn the_approval_counts_pytorch_and_no_repository_means_no_licence() {
    let engine = ScriptedEngine::new();
    let (core, _models) = core_with(engine.clone(), Arc::new(Hub)).await;
    core.post(
        "/api/models/agent",
        write_model_body(recipe("musicgen-small"), ADAPTER),
    )
    .await;
    let a = core.get("/api/models/approvals").await.json();
    let req = &a["approvals"][0]["agent"];
    fetches(req, 2.0);

    let mut bare = recipe("pip-bundled");
    bare["files"] = json!([]);
    core.post("/api/models/agent", write_model_body(bare, ADAPTER))
        .await;
    let a = core.get("/api/models/approvals").await.json();
    let req = a["approvals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["agent"]["model"] == "pip-bundled")
        .unwrap()["agent"]
        .clone();
    assert_eq!(req["license"], "unknown", "{req}");
    assert_eq!(req["commercial"], Value::Null, "{req}");
}

/// An adapter that returns its file as an absolute path inside out works for the try and for generate; one outside
/// out does not work.
#[tokio::test(flavor = "multi_thread")]
async fn files_are_named_inside_out_whatever_the_adapter_returns() {
    let engine = ScriptedEngine::new();
    *engine.reply.lock().unwrap() = Arc::new(|_, job| {
        let out = PathBuf::from(job["out"].as_str().unwrap());
        tone_wav(&out.join("music.wav"));
        (
            vec![
                json!({"result": {"kind": "audio", "files": [out.join("music.wav").to_string_lossy()]}}),
            ],
            0,
        )
    });
    let (core, _models) = core_with(engine.clone(), Arc::new(Hub)).await;
    core.post(
        "/api/models/agent",
        write_model_body(recipe("musicgen-small"), ADAPTER),
    )
    .await;
    assert_eq!(approve_first(&core).await["result"]["works"], true);
    let dir = core.tmp.path().join("proj");
    core.post(
        "/api/project/create",
        json!({"dir": dir.to_string_lossy(), "name": "P"}),
    )
    .await;
    let g = core
        .post(
            "/api/generate",
            json!({"model": "musicgen-small", "inputs": {"prompt": "x"}}),
        )
        .await;
    let j = job_done(&core, g.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");

    let elsewhere = core.tmp.path().join("elsewhere.wav");
    tone_wav(&elsewhere);
    let e2 = elsewhere.clone();
    *engine.reply.lock().unwrap() = Arc::new(move |_, _| {
        (
            vec![json!({"result": {"kind": "audio", "files": [e2.to_string_lossy()]}})],
            0,
        )
    });
    core.post(
        "/api/models/agent",
        write_model_body(recipe("outside-out"), ADAPTER),
    )
    .await;
    let list = core.get("/api/models/approvals").await.json();
    let aid = list["approvals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["agent"]["model"] == "outside-out")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let r = core
        .post(
            &format!("/api/models/approvals/{aid}"),
            json!({ "approve": true }),
        )
        .await;
    let j = job_done(&core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["result"]["works"], false, "{j}");
    assert!(
        j["result"]["error"].as_str().unwrap().contains("out"),
        "{j}"
    );
}

// --- the decoder rule (Task 10) ---------------------------------------------------------------------------------

const MINIMAX_SHAPE: &str = "import os\nimport torch\n\ndt = torch.bfloat16\n\ndef load(root):\n    return Pipe(\n        vocoder=MiniMaxMusic3Vocoder.from_pretrained(os.path.join(root, \"vocoder\"), torch_dtype=dt),\n    )\n\ndef generate(inputs, out, report):\n    return {\"kind\": \"audio\", \"files\": []}\n";
const DECODER_NOTE: &str = "Load the decoder (VAE/vocoder) in float32: in half precision it adds noise (hiss in audio, banding in pictures).";

#[test]
fn a_decoder_in_half_precision_gets_a_note() {
    assert_eq!(
        agent::decoder_note(MINIMAX_SHAPE).as_deref(),
        Some(DECODER_NOTE)
    );
    let on_the_line = "vae = AutoencoderKL.from_pretrained(p, torch_dtype=torch.float16)\n";
    assert!(agent::decoder_note(on_the_line).is_some());
    let half = "x = Decoder.from_pretrained(p, dtype=torch.half)\n";
    assert!(agent::decoder_note(half).is_some());
}

#[test]
fn a_float32_decoder_gets_none() {
    let fp32 = MINIMAX_SHAPE.replace("torch.bfloat16", "torch.float32");
    assert_eq!(agent::decoder_note(&fp32), None);
    // A half-precision transformer is fine; only decoders are named.
    let model = "dt = torch.bfloat16\nm = Transformer.from_pretrained(p, torch_dtype=dt)\nvocoder = V.from_pretrained(p, torch_dtype=torch.float32)\n";
    assert_eq!(agent::decoder_note(model), None);
    assert_eq!(agent::decoder_note(ADAPTER_PLAIN), None);
}

const ADAPTER_PLAIN: &str = "def generate(inputs, out, report):\n    return {}\n";

/// The note reaches the agent both when the user is asked first and when a fix goes straight to a try.
#[tokio::test(flavor = "multi_thread")]
async fn the_decoder_note_is_in_the_answer() {
    let engine = ScriptedEngine::new();
    *engine.reply.lock().unwrap() = Arc::new(|_, _| (vec![json!({"error": "first try fails"})], 1));
    let (core, _models) = core_with(engine.clone(), Arc::new(Hub)).await;
    let r = core
        .post(
            "/api/models/agent",
            write_model_body(recipe("musicgen-small"), MINIMAX_SHAPE),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert!(r.text().contains(DECODER_NOTE), "{}", r.text());
    approve_first(&core).await;
    makes_a_tone(&engine);
    let r = core
        .post(
            "/api/models/agent",
            write_model_body(recipe("musicgen-small"), &format!("{MINIMAX_SHAPE}# fix\n")),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["note"], DECODER_NOTE);
}

/// A model made before the decoder rule may load its decoder in half precision: the store's card and list_models say
/// so (`note`), so people and agents see why it may sound or look noisy. A model that loads it in float32 has none.
#[tokio::test(flavor = "multi_thread")]
async fn a_model_with_a_half_precision_decoder_is_marked_where_it_is_listed() {
    let engine = ScriptedEngine::new();
    makes_a_tone(&engine);
    let (core, _models) = core_with(engine.clone(), Arc::new(Hub)).await;
    core.post(
        "/api/models/agent",
        write_model_body(recipe("musicgen-small"), MINIMAX_SHAPE),
    )
    .await;
    assert_eq!(approve_first(&core).await["result"]["works"], true);
    core.post(
        "/api/models/agent",
        write_model_body(recipe("plain-music"), ADAPTER),
    )
    .await;
    assert_eq!(approve_first(&core).await["result"]["works"], true);
    let store = core.get("/api/models/store?source=installed").await.json();
    let card = |id: &str| {
        store["cards"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap_or_else(|| panic!("{id} in {store}"))
            .clone()
    };
    assert_eq!(card("musicgen-small")["note"], DECODER_NOTE);
    assert!(card("plain-music").get("note").is_none(), "{store}");
    let list = core.get("/api/models").await.json();
    let listed = |id: &str| {
        list["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .unwrap_or_else(|| panic!("{id} in {list}"))
            .clone()
    };
    assert_eq!(listed("musicgen-small")["note"], DECODER_NOTE);
    assert!(listed("plain-music").get("note").is_none(), "{list}");
}

/// M15: `addons` is the engine's own input (the add-ons of a run): a recipe input may not take that id.
#[test]
fn a_recipe_input_named_addons_is_refused() {
    let mut r = recipe("musicgen-small");
    r["inputs"] = json!([
        { "id": "prompt", "type": "text", "label": "Prompt", "required": true },
        { "id": "addons", "type": "text", "label": "Add-ons" }
    ]);
    let e = agent::check(&submitted(r, ADAPTER), &[]).unwrap_err();
    assert!(e.contains("addons") && e.contains("recipe.inputs"), "{e}");
}

/// An input that trades quality for speed (a Turbo LoRA, fewer steps) is one the agent asks the user about before the
/// first run (`ask`); it is a choice whose hint says what each option is, so the user can be told exactly
/// (the user, 2026-12-19: "물어보고 해야지", "정확이 뭔지 알려줘야지 유저한테").
#[test]
fn an_asked_input_is_kept_and_listed() {
    let mut r = recipe("musicgen-small");
    r["inputs"] = json!([
        { "id": "prompt", "type": "text", "label": "Prompt", "required": true },
        { "id": "speed", "type": "choice", "label": "Speed", "options": ["full", "turbo"], "default": "full",
          "ask": true,
          "hint": "full: the base model as its makers run it, 30 steps. turbo: lightx2v's Turbo LoRA (not the maker's), 8 steps, about 4x faster; fine background, hands and fast motion can break." }
    ]);
    let checked = agent::check(&submitted(r, ADAPTER), &[]).unwrap();
    let speed = checked.inputs.iter().find(|i| i.id == "speed").unwrap();
    assert!(speed.ask);
    let listed = serde_json::to_value(speed).unwrap();
    assert_eq!(listed["ask"], true, "{listed}");
    // an ordinary input says nothing about asking
    let prompt =
        serde_json::to_value(checked.inputs.iter().find(|i| i.id == "prompt").unwrap()).unwrap();
    assert!(prompt.get("ask").is_none(), "{prompt}");
}

#[test]
fn an_asked_input_must_be_a_choice_whose_hint_names_every_option() {
    let asked = |input: Value| {
        let mut r = recipe("musicgen-small");
        r["inputs"] =
            json!([{ "id": "prompt", "type": "text", "label": "Prompt", "required": true }, input]);
        agent::check(&submitted(r, ADAPTER), &[])
    };
    let e = asked(
        json!({ "id": "steps", "type": "integer", "label": "Steps", "ask": true,
        "hint": "fewer steps are faster and rougher" }),
    )
    .unwrap_err();
    assert!(e.contains("\"steps\"") && e.contains("choice"), "{e}");
    let e = asked(
        json!({ "id": "speed", "type": "choice", "label": "Speed", "options": ["full", "turbo"],
        "default": "full", "ask": true }),
    )
    .unwrap_err();
    assert!(e.contains("\"speed\"") && e.contains("hint"), "{e}");
    let e = asked(
        json!({ "id": "speed", "type": "choice", "label": "Speed", "options": ["full", "turbo"],
        "default": "full", "ask": true, "hint": "turbo: a LoRA for 8 steps, faster and rougher" }),
    )
    .unwrap_err();
    assert!(
        e.contains("full"),
        "the option the hint leaves out is named: {e}"
    );
}

/// An input type the generate form does not know (an audio file is `asset`) is refused up front, not at the first try.
#[tokio::test(flavor = "multi_thread")]
async fn write_model_refuses_an_unknown_input_type_and_names_the_allowed_ones() {
    let engine = ScriptedEngine::new();
    let (core, _models) = core_with(engine.clone(), Arc::new(Hub)).await;
    let mut r = recipe("voice-clone");
    r["inputs"] = json!([
        { "id": "prompt", "type": "text", "label": "Prompt", "required": true },
        { "id": "reference", "type": "audio", "label": "Reference voice" }
    ]);
    let res = core
        .post("/api/models/agent", write_model_body(r, ADAPTER))
        .await;
    assert_eq!(res.status, 400, "{}", res.text());
    let t = res.text();
    for want in [
        "audio",
        "reference",
        "text",
        "asset",
        "choice",
        "integer",
        "number",
    ] {
        assert!(t.contains(want), "{want} in {t}");
    }
}
