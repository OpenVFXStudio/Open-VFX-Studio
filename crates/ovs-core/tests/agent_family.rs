//! Agent-made families (stage 2b plan, Task 6): for a model OVS cannot wire by itself, the user's agent writes the
//! family (family.json + family.py + recipe) with `write_family`; the user allows it; OVS installs it, tries it once
//! in the engine and keeps it only when the trial passes. No Python, GPU or download is used.
use crate::common;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use ovs_core::models::Models;
use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const GGUF_SHA: &str = "89abcdef0123456789abcdef0123456789abcdef";
const ID: &str = "tiny-dit";

/// family.py as an agent writes it; `FAIL_TRIAL` in it makes the fake engine's run fail.
const FAMILY_PY: &str = "CLASSES = {\"transformer\": \"diffusers:TinyTransformer\", \"vae\": \"diffusers:AutoencoderKL\"}\n\ndef build(parts, files):\n    return parts\n\ndef run(pipe, inputs, out, report):\n    return {\"kind\": \"image\", \"files\": [\"image.png\"], \"seed\": 1}\n";

fn family_json() -> Value {
    json!({
        "id": ID, "name": "Tiny DiT",
        "parts": {
            "transformer": { "role": "denoiser", "variants": [
                { "id": "bf16", "precision": "bf16", "format": "diffusers",
                  "files": { "repo": "acme/tiny-dit", "allow": ["transformer/*"] }, "vramGb": 2.0, "diskGb": 2.0 },
                { "id": "q4", "precision": "q4", "format": "gguf", "file": "tiny-dit-Q4_K_M.gguf",
                  "files": { "repo": "acme/tiny-dit-gguf", "allow": ["tiny-dit-Q4_K_M.gguf"] }, "vramGb": 1.0, "diskGb": 1.0 }
            ] },
            "vae": { "role": "decoder", "precision": "fp32", "variants": [
                { "id": "bf16", "precision": "bf16", "format": "diffusers",
                  "files": { "repo": "acme/tiny-dit", "allow": ["vae/*"] }, "vramGb": 0.5, "diskGb": 0.2 }
            ] }
        },
        "packages": [{ "name": "diffusers>=0.43", "licence": "Apache-2.0" }]
    })
}

fn recipe_json() -> Value {
    json!({
        "id": ID, "name": "Tiny DiT", "kind": "image", "output": "image", "capabilities": ["text-to-image"],
        "summary": "A tiny DiT for tests.", "family": ID,
        "files": [{ "repo": "acme/tiny-dit", "allow": ["model_index.json", "scheduler/*"] }],
        "inputs": [
            { "id": "prompt", "type": "text", "label": "Prompt", "required": true },
            { "id": "steps", "type": "integer", "label": "Steps", "min": 1, "max": 50 }
        ],
        "guide": "Describe the picture in one sentence; 20 steps work best. Model card: https://huggingface.co/acme/tiny-dit"
    })
}

fn body(family: Value, family_py: &str) -> Value {
    json!({
        "family": family, "familyPy": family_py, "recipe": recipe_json(),
        "example": { "prompt": "a cat" },
        "notes": { "leavesOut": [] },
        "actor": { "kind": "agent", "name": "claude-test" }
    })
}

/// Hugging Face: the repository and its GGUF sibling.
struct Hub;
impl ovs_core::agent_install::Fetch for Hub {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        let v = if url.contains("api/models/acme/tiny-dit-gguf?") {
            json!({ "id": "acme/tiny-dit-gguf", "sha": GGUF_SHA, "gated": false, "cardData": { "license": "apache-2.0" },
                    "siblings": [{ "rfilename": "tiny-dit-Q4_K_M.gguf", "size": 1_000_000_000u64 },
                                 { "rfilename": "tiny-dit-Q8_0.gguf", "size": 2_000_000_000u64 }] })
        } else if url.contains("api/models/acme/tiny-dit?") {
            json!({ "id": "acme/tiny-dit", "sha": SHA, "gated": false, "cardData": { "license": "apache-2.0" },
                    "siblings": [
                        { "rfilename": "model_index.json", "size": 1000 },
                        { "rfilename": "scheduler/scheduler_config.json", "size": 1000 },
                        { "rfilename": "transformer/diffusion_pytorch_model.safetensors", "size": 2_000_000_000u64 },
                        { "rfilename": "vae/diffusion_pytorch_model.safetensors", "size": 200_000_000u64 },
                        { "rfilename": "README.md", "size": 1000 }
                    ] })
        } else {
            return Err(std::io::Error::other(format!("no canned answer for {url}")));
        };
        Ok(serde_json::to_vec(&v).unwrap())
    }
}

// --- A fake engine: nvidia-smi, uv and `python -m ovs_engine` (fetch, and the long-lived engine) ------------------

/// (program, args, stdin or the engine's request line) of one spawn.
type Call = (String, Vec<String>, String);
/// One engine run: (which engine process, the family folder, the family.py it ran, the inputs).
type Run = (usize, String, String, Value);

#[derive(Default)]
struct Fake {
    calls: Arc<Mutex<Vec<Call>>>,
    runs: Arc<Mutex<Vec<Run>>>,
    starts: Arc<AtomicUsize>,
    /// The text of each `--constraint` file a `uv pip install` got.
    constraints: Arc<Mutex<Vec<String>>>,
    /// What `uv pip freeze` prints and its exit code (none: [`FREEZE`], 0).
    freeze: Arc<Mutex<Option<(String, i32)>>>,
}

/// What the engine environment has, as `uv pip freeze` prints it.
const FREEZE: &str = "diffusers==0.43.0
ftfy==6.3.1
huggingface-hub==1.2.0
numpy==2.1.0
Pillow==10.0.0
requests==2.32.0
timm==1.0.15
torch==2.7.0+cu128
transformers==5.0.0
";

impl Fake {
    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
    fn runs(&self) -> Vec<Run> {
        self.runs.lock().unwrap().clone()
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

/// A 1×1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

impl Spawner for Fake {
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
        if let Some(at) = args.iter().position(|a| a == "--constraint") {
            let text = std::fs::read_to_string(&args[at + 1]).unwrap_or_default();
            self.constraints.lock().unwrap().push(text);
        }
        if args.last().map(String::as_str) == Some("engine") {
            let n = self.starts.fetch_add(1, Ordering::SeqCst) + 1;
            tokio::spawn(play_engine(
                n,
                program,
                args,
                in_r,
                out_w,
                tx,
                log,
                self.runs.clone(),
            ));
        } else {
            let freeze = self.freeze.clone();
            tokio::spawn(async move {
                let mut stdin = String::new();
                if args.iter().any(|x| x == "fetch") {
                    let _ = in_r.read_to_string(&mut stdin).await;
                }
                log.lock()
                    .unwrap()
                    .push((program.clone(), args.clone(), stdin));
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
                } else if args.first().map(String::as_str) == Some("pip")
                    && args.get(1).map(String::as_str) == Some("freeze")
                {
                    // What the engine environment has now.
                    let (text, code) = freeze
                        .lock()
                        .unwrap()
                        .clone()
                        .unwrap_or_else(|| (FREEZE.to_string(), 0));
                    let _ = out_w.write_all(text.as_bytes()).await;
                    code
                } else if args.first().map(String::as_str) == Some("pip")
                    && args.iter().any(|a| a == "--constraint")
                    && args.iter().any(|a| a.starts_with("needs-old-diffusers"))
                {
                    let _ = out_w
                        .write_all(b"No solution found: needs-old-diffusers depends on diffusers<0.30 and you require diffusers==0.43.0
")
                        .await;
                    1
                } else if args.first().map(String::as_str) == Some("pip") {
                    0
                } else if args.iter().any(|x| x == "fetch") {
                    let _ = out_w
                        .write_all(b"{\"message\": \"model files ready\"}\n")
                        .await;
                    0
                } else {
                    1
                };
                drop(out_w);
                drop(in_r);
                let _ = tx.send(code);
            });
        }
        let (_, err_r) = tokio::io::duplex(16);
        Ok(Spawned {
            stdin: Some(Box::new(in_w)),
            stdout: Some(Box::new(out_r)),
            stderr: Some(Box::new(err_r)),
            child: Box::new(Done(Some(rx))),
        })
    }
}

/// The long-lived engine. Like the real one it reads a folder's family.py once and keeps it while it lives.
#[allow(clippy::too_many_arguments)]
async fn play_engine(
    n: usize,
    p: String,
    a: Vec<String>,
    in_r: tokio::io::DuplexStream,
    mut out_w: tokio::io::DuplexStream,
    tx: tokio::sync::oneshot::Sender<i32>,
    log: Arc<Mutex<Vec<Call>>>,
    runs: Arc<Mutex<Vec<Run>>>,
) {
    use tokio::io::AsyncBufReadExt;
    let say = |v: Value| format!("{v}\n");
    let _ = out_w
        .write_all(say(json!({"ready": true})).as_bytes())
        .await;
    let mut code_of: HashMap<String, String> = HashMap::new();
    let mut lines = tokio::io::BufReader::new(in_r).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        log.lock()
            .unwrap()
            .push((p.clone(), a.clone(), line.clone()));
        let answer = match req["op"].as_str().unwrap_or_default() {
            "run" => {
                let dir = req["family"].as_str().unwrap_or_default().to_string();
                let code = code_of
                    .entry(dir.clone())
                    .or_insert_with(|| {
                        std::fs::read_to_string(PathBuf::from(&dir).join("family.py"))
                            .unwrap_or_default()
                    })
                    .clone();
                runs.lock()
                    .unwrap()
                    .push((n, dir, code.clone(), req["inputs"].clone()));
                if code.contains("HOLD_TRIAL") {
                    // A long trial: answered only by a cancel.
                    continue;
                }
                if code.contains("FAIL_TRIAL") {
                    json!({"id": req["id"], "error": "NameError: name 'pipe' is not defined"})
                } else {
                    let out = PathBuf::from(req["out"].as_str().unwrap());
                    std::fs::write(out.join("image.png"), PNG).unwrap();
                    json!({"id": req["id"], "result": {"kind": "image", "files": ["image.png"]}})
                }
            }
            "cancel" => json!({"id": req["id"], "error": "cancelled"}),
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

struct Setup {
    core: Core,
    models: Arc<Models>,
    engine: Arc<Fake>,
}

async fn setup() -> Setup {
    let engine = Arc::new(Fake::default());
    let home = Tmp::new("ovs-agent-family-");
    let shipped = home.path().join("shipped").join("recipes");
    std::fs::create_dir_all(&shipped).unwrap();
    let models = Arc::new(crate::common::models(
        shipped,
        PathBuf::from("engine"),
        home.path().join("내 OVS 홈"),
        engine.clone(),
        Arc::new(Hub),
        None,
    ));
    models.set_system_for_tests(Some(ovs_core::models::sysinfo::SystemInfo {
        os: crate::common::nvidia_pc().os.to_string(),
        gpu: ovs_core::models::gpu::Gpu {
            vendor: "nvidia".into(),
            name: "Test GPU".into(),
            vram_gb: 24.0,
        },
        ram_gb: 64.0,
        free_disk_gb: 500.0,
    }));
    let uv = models.paths.uv();
    std::fs::create_dir_all(uv.parent().unwrap()).unwrap();
    std::fs::write(&uv, "").unwrap();
    let core = Core::boot_with(Boot {
        home: Some(home),
        models: Some(models.clone()),
        ..Default::default()
    })
    .await;
    Setup {
        core,
        models,
        engine,
    }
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
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("job {id} did not end");
}

async fn approve_first(core: &Core) -> Value {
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

const ROUTE: &str = "/api/models/families/agent";

fn pips(e: &Fake) -> usize {
    e.calls()
        .iter()
        .filter(|c| c.1.first().map(String::as_str) == Some("pip"))
        .count()
}

/// From write_family to a family like any other: the user is asked with what downloads and that its code runs in the
/// engine; then OVS installs it, tries it once from `next/`, and keeps it in `<id>/` once the trial passed.
#[tokio::test(flavor = "multi_thread")]
async fn a_family_the_agent_writes_is_tried_and_kept() {
    let s = setup().await;
    let r = s.core.post(ROUTE, body(family_json(), FAMILY_PY)).await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "NeedsApproval", "{}", r.text());
    assert_eq!(pips(&s.engine), 0, "nothing installs before the yes");

    let list = s.core.get("/api/models/approvals").await.json();
    let a = &list["approvals"][0];
    assert_eq!(a["kind"], "agentFamily", "{a}");
    assert_eq!(a["client"], "claude-test");
    let req = &a["agent"];
    assert_eq!(req["code"], true, "{req}");
    assert_eq!(
        req["adapter"], FAMILY_PY,
        "the code the user can read: {req}"
    );
    assert_eq!(req["license"], "apache-2.0", "{req}");
    assert_eq!(req["commercial"], true, "{req}");
    assert!(
        req["packages"]
            .as_array()
            .unwrap()
            .contains(&json!("diffusers>=0.43")),
        "{req}"
    );
    // What this PC downloads: the shared files and the variants it would install (bf16 on 24 GB), not the GGUF.
    let mut files: Vec<&str> = req["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    files.sort();
    assert_eq!(
        files,
        [
            "model_index.json",
            "scheduler/scheduler_config.json",
            "transformer/diffusion_pytorch_model.safetensors",
            "vae/diffusion_pytorch_model.safetensors"
        ],
        "{req}"
    );

    let j = approve_first(&s.core).await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(j["result"]["works"], true, "{j}");
    assert_eq!(j["result"]["trial"], "ok", "{j}");

    // Tried from a copy of next/, with the trial's small inputs and the agent's example.
    let runs = s.engine.runs();
    assert_eq!(runs.len(), 1, "{runs:?}");
    let (_, dir, code, inputs) = &runs[0];
    assert!(
        PathBuf::from(dir).ends_with("trying"),
        "a copy of next/: {dir}"
    );
    assert_eq!(code, FAMILY_PY);
    assert_eq!(inputs["prompt"], "a cat", "{inputs}");
    assert_eq!(inputs["width"], 256, "{inputs}");
    assert_eq!(inputs["steps"], 2, "{inputs}");

    // Kept: the family in <id>/, its recipe listed (made by the agent), installed, trial ok; next/ is gone.
    let fam = s.models.paths.home_families().join(ID);
    assert_eq!(
        std::fs::read_to_string(fam.join("family.py")).unwrap(),
        FAMILY_PY
    );
    assert!(!fam.join("next").exists());
    assert!(
        fam.join("allowed.json").is_file(),
        "what the user allowed stays"
    );
    // Swapped in: nothing is left beside the kept family and recipe.
    for dir in [
        s.models.paths.home_families(),
        s.models.paths.generated_recipes(),
    ] {
        let names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, [ID], "{}", dir.display());
    }
    let f = s.models.family(ID).expect("the family reads");
    assert_eq!(f.dir, fam);
    assert!(!f.generated);
    // Pinned to the commits OVS read.
    assert_eq!(
        f.parts["transformer"].variants[1].files.revision.as_deref(),
        Some(GGUF_SHA)
    );
    let rec = s.models.recipe(ID).expect("listed once it works");
    assert_eq!(rec.family.as_deref(), Some(ID));
    assert_eq!(rec.source.as_deref(), Some("agent"));
    assert_eq!(rec.files[0].revision.as_deref(), Some(SHA));
    assert!(s.models.installed(ID));
    let marker: Value =
        serde_json::from_str(&std::fs::read_to_string(s.models.paths.marker(ID)).unwrap()).unwrap();
    assert_eq!(marker["trial"], "ok", "{marker}");
    // Into the shared engine environment, never one of its own.
    assert!(!s.models.paths.home.join("envs").join(ID).exists());
    // The engine that ran next/ was stopped: a run of <id>/ reads the kept code afresh.
    assert_eq!(
        s.models.engines.status().await["running"],
        false,
        "the engine is stopped once the family is kept"
    );
    let all = s.core.get("/api/models").await.json();
    assert!(
        all["models"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == ID && m["installed"] == true && m.get("rulesBehind").is_none()),
        "{all}"
    );
    // Stamped with the rules it was written by (spec 2026-12-15-family-rules-version-design.md).
    let kept = s.models.paths.home_families().join(ID).join("family.json");
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(kept).unwrap()).unwrap();
    assert_eq!(
        kept["rules"],
        ovs_core::models::family_rules::FAMILY_RULES,
        "{kept}"
    );
}

/// A family written by older rules (a family.json without a number counts as 1) is listed with what changed since.
#[tokio::test]
async fn a_family_written_by_older_rules_says_what_changed_since() {
    let s = setup().await;
    let r = s.core.post(ROUTE, body(family_json(), FAMILY_PY)).await;
    assert_eq!(r.status, 409, "{}", r.text());
    let j = approve_first(&s.core).await;
    assert_eq!(j["result"]["works"], true, "{j}");
    let path = s.models.paths.home_families().join(ID).join("family.json");
    let mut f: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    f.as_object_mut().unwrap().remove("rules");
    std::fs::write(&path, serde_json::to_string_pretty(&f).unwrap()).unwrap();

    let all = s.core.get("/api/models").await.json();
    let m = all["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == ID)
        .cloned()
        .expect("listed");
    let want: Vec<Value> = ovs_core::models::family_rules::behind(None)
        .into_iter()
        .map(Value::from)
        .collect();
    assert!(!want.is_empty());
    assert_eq!(m["rulesBehind"], Value::Array(want), "{m}");

    // Brought up to today's rules, it says what it leaves out, as a new one does.
    let mut again = body(family_json(), &format!("{FAMILY_PY}# today's rules\n"));
    again.as_object_mut().unwrap().remove("notes");
    let r = s.core.post(ROUTE, again.clone()).await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.text().contains("notes.leavesOut"), "{}", r.text());
    again["notes"] = json!({ "leavesOut": ["Reference clips: out of memory on this card."] });
    let r = s.core.post(ROUTE, again).await;
    assert_eq!(r.json()["error"]["code"], "NeedsApproval", "{}", r.text());
}

/// The user is asked first; once the family works, any change asks again.
#[tokio::test(flavor = "multi_thread")]
async fn it_asks_first_and_again_after_a_change() {
    let s = setup().await;
    let r = s.core.post(ROUTE, body(family_json(), FAMILY_PY)).await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(approve_first(&s.core).await["result"]["works"], true);

    let changed = format!("{FAMILY_PY}# a change after it works\n");
    let pips_before = pips(&s.engine);
    let r = s.core.post(ROUTE, body(family_json(), &changed)).await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "NeedsApproval");
    assert_eq!(
        pips(&s.engine),
        pips_before,
        "nothing installs before the yes"
    );
    // The working family is untouched until the new version passes.
    assert_eq!(
        std::fs::read_to_string(s.models.paths.home_families().join(ID).join("family.py")).unwrap(),
        FAMILY_PY
    );
    let j = approve_first(&s.core).await;
    assert_eq!(j["result"]["works"], true, "{j}");
    assert_eq!(
        std::fs::read_to_string(s.models.paths.home_families().join(ID).join("family.py")).unwrap(),
        changed
    );
}

/// A family.json OVS cannot run is refused with what to fix (the family check's words); nothing is kept or asked.
#[tokio::test(flavor = "multi_thread")]
async fn bad_family_json_is_refused_with_why() {
    let s = setup().await;
    let mut no_variants = family_json();
    no_variants["parts"]["transformer"]["variants"] = json!([]);
    let mut no_file = family_json();
    no_file["parts"]["transformer"]["variants"][1]
        .as_object_mut()
        .unwrap()
        .remove("file");
    let mut not_parsed = family_json();
    not_parsed["parts"]["vae"]["role"] = json!("painter");
    let mut bad_precision = family_json();
    bad_precision["parts"]["vae"]["precision"] = json!("fp64");
    let mut gpl = family_json();
    gpl["parts"]["transformer"]["variants"][0]["files"]["allow"] = json!(["transformer/"]);
    for (bad, words) in [
        (no_variants, "part transformer has no variants"),
        (no_file, "a gguf variant names its file"),
        (not_parsed, "painter"),
        (bad_precision, "fp64"),
        (gpl, "allow"),
    ] {
        let r = s.core.post(ROUTE, body(bad, FAMILY_PY)).await;
        assert_eq!(r.status, 400, "{words}: {}", r.text());
        assert_eq!(r.json()["error"]["code"], "Invalid");
        let msg = r.json()["error"]["message"].as_str().unwrap().to_string();
        assert!(msg.contains(words), "{words}: {msg}");
    }
    // A GPL package is not taken (OVS's dependency rules keep GPL code out).
    let mut gpl = family_json();
    gpl["packages"] = json!([{ "name": "somepkg", "licence": "GPL-3.0" }]);
    let r = s.core.post(ROUTE, body(gpl, FAMILY_PY)).await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.text().contains("GPL"), "{}", r.text());
    // The recipe is the family's.
    let mut b = body(family_json(), FAMILY_PY);
    b["recipe"]["id"] = json!("another-id");
    let r = s.core.post(ROUTE, b).await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.text().contains("family"), "{}", r.text());

    assert!(!s.models.paths.home_families().join(ID).exists());
    assert_eq!(
        s.core.get("/api/models/approvals").await.json()["approvals"],
        json!([])
    );
}

/// family.py defines build and run (its own, or taken from OVS's generic module).
#[tokio::test(flavor = "multi_thread")]
async fn family_py_must_define_build_and_run() {
    let s = setup().await;
    for (code, missing) in [
        ("def build(parts, files):\n    return parts\n", "run"),
        (
            "def run(pipe, inputs, out, report):\n    return {}\n",
            "build",
        ),
        (
            "def rebuild(parts, files):\n    pass\ndef runner(pipe, inputs, out, report):\n    pass\n",
            "build",
        ),
    ] {
        let r = s.core.post(ROUTE, body(family_json(), code)).await;
        assert_eq!(r.status, 400, "{code}: {}", r.text());
        let msg = r.json()["error"]["message"].as_str().unwrap().to_string();
        assert!(
            msg.contains("familyPy") && msg.contains(missing),
            "{code}: {msg}"
        );
    }
    let generic = "from ovs_engine import generic\n\nCLASSES = {\"transformer\": \"diffusers:TinyTransformer\"}\nbuild, run = generic.family(\"diffusers:TinyPipeline\", \"image\")\n";
    let r = s.core.post(ROUTE, body(family_json(), generic)).await;
    assert_eq!(
        r.status,
        409,
        "the generic module's build and run: {}",
        r.text()
    );
}

/// A failed trial keeps the version in next/ with why; the fix (same download) goes straight to a new trial, which
/// runs the new code in a fresh engine (the engine keeps a family.py once read).
#[tokio::test(flavor = "multi_thread")]
async fn a_retry_runs_the_new_code() {
    let s = setup().await;
    let broken = format!("{FAMILY_PY}# FAIL_TRIAL\n");
    s.core.post(ROUTE, body(family_json(), &broken)).await;
    let j = approve_first(&s.core).await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(j["result"]["works"], false, "{j}");
    let err = j["result"]["error"].as_str().unwrap();
    assert!(err.contains("NameError"), "{j}");
    assert!(
        j["result"]["trial"]
            .as_str()
            .unwrap()
            .starts_with("failed: "),
        "{j}"
    );
    let fam = s.models.paths.home_families().join(ID);
    assert!(
        std::fs::read_to_string(fam.join("next").join("last-error.txt"))
            .unwrap()
            .contains("NameError")
    );
    assert!(!fam.join("family.json").exists(), "not kept");
    assert!(s.models.recipe(ID).is_none(), "not listed");

    let r = s.core.post(ROUTE, body(family_json(), FAMILY_PY)).await;
    assert_eq!(r.status, 200, "a fix within what was allowed: {}", r.text());
    let j = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["result"]["works"], true, "{j}");

    let runs = s.engine.runs();
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(runs[1].2, FAMILY_PY, "the new code ran");
    assert_ne!(runs[0].0, runs[1].0, "in a fresh engine");
    assert!(fam.join("family.json").is_file());
    assert!(!fam.join("next").exists());
}

/// A new version that fails its trial changes nothing of the family that works; the list says why it failed.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_new_version_keeps_the_working_family() {
    let s = setup().await;
    s.core.post(ROUTE, body(family_json(), FAMILY_PY)).await;
    assert_eq!(approve_first(&s.core).await["result"]["works"], true);

    let broken = format!("{FAMILY_PY}# FAIL_TRIAL\n");
    let r = s.core.post(ROUTE, body(family_json(), &broken)).await;
    assert_eq!(r.status, 409, "{}", r.text());
    let j = approve_first(&s.core).await;
    assert_eq!(j["result"]["works"], false, "{j}");

    let fam = s.models.paths.home_families().join(ID);
    assert_eq!(
        std::fs::read_to_string(fam.join("family.py")).unwrap(),
        FAMILY_PY
    );
    assert!(s.models.recipe(ID).is_some(), "still listed");
    assert!(s.models.installed(ID));
    let all = s.core.get("/api/models").await.json();
    let me = all["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == ID)
        .cloned()
        .unwrap();
    assert!(
        me["agentError"]
            .as_str()
            .unwrap_or_default()
            .contains("NameError"),
        "{me}"
    );
}

/// A shipped family (or one OVS generated) is not the agent's to replace.
#[tokio::test(flavor = "multi_thread")]
async fn a_shipped_id_cannot_be_replaced() {
    let s = setup().await;
    let shipped = s.models.families_dir.join(ID);
    std::fs::create_dir_all(&shipped).unwrap();
    let mut f = family_json();
    for part in ["transformer", "vae"] {
        for v in f["parts"][part]["variants"].as_array_mut().unwrap() {
            v["files"]["revision"] = json!(SHA);
        }
    }
    std::fs::write(shipped.join("family.json"), f.to_string()).unwrap();
    assert!(s.models.family(ID).is_some());

    let r = s.core.post(ROUTE, body(family_json(), FAMILY_PY)).await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.text().contains("ships"), "{}", r.text());
    assert!(!s.models.paths.home_families().join(ID).exists());
    assert_eq!(
        s.core.get("/api/models/approvals").await.json()["approvals"],
        json!([])
    );

    // Nor one OVS generated from a Hugging Face repository.
    let gen_id = "hf--acme--tiny-dit";
    let gen_dir = s.models.paths.home_families().join(gen_id);
    std::fs::create_dir_all(&gen_dir).unwrap();
    let mut g = f.clone();
    g["id"] = json!(gen_id);
    g["generated"] = json!(true);
    std::fs::write(gen_dir.join("family.json"), g.to_string()).unwrap();
    let mut fam = family_json();
    fam["id"] = json!(gen_id);
    let mut b = body(fam, FAMILY_PY);
    b["recipe"]["id"] = json!(gen_id);
    b["recipe"]["family"] = json!(gen_id);
    let r = s.core.post(ROUTE, b).await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.text().contains("generated"), "{}", r.text());
}

// --- Fix round 1 ----------------------------------------------------------------------------------------------------

/// The trial stays small whatever the example asks: its size, steps (and frames) win; the example's other inputs stay.
#[tokio::test(flavor = "multi_thread")]
async fn the_trials_small_size_wins_over_the_example() {
    let s = setup().await;
    let mut b = body(family_json(), FAMILY_PY);
    b["recipe"]["inputs"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": "width", "type": "integer", "label": "Width" }));
    b["example"] = json!({ "prompt": "a cat", "width": 1024, "steps": 50 });
    let r = s.core.post(ROUTE, b).await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(approve_first(&s.core).await["result"]["works"], true);
    let runs = s.engine.runs();
    let inputs = &runs[0].3;
    assert_eq!(inputs["prompt"], "a cat", "{inputs}");
    assert_eq!(inputs["width"], 256, "{inputs}");
    assert_eq!(inputs["height"], 256, "{inputs}");
    assert_eq!(inputs["steps"], 2, "{inputs}");
}

/// The user allows the version they were shown: if the agent changed it after the user was asked, the yes runs nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_family_changed_after_the_user_was_asked_is_not_run() {
    let s = setup().await;
    let r = s.core.post(ROUTE, body(family_json(), FAMILY_PY)).await;
    assert_eq!(r.status, 409, "{}", r.text());
    // A newer write_family lands (its files written) before the user answers the first one.
    let next = s.models.paths.home_families().join(ID).join("next");
    let newer = format!("{FAMILY_PY}# newer, not shown to the user\n");
    std::fs::write(next.join("family.py"), &newer).unwrap();

    let list = s.core.get("/api/models/approvals").await.json();
    let id = list["approvals"][0]["id"].as_str().unwrap().to_string();
    let r = s
        .core
        .post(
            &format!("/api/models/approvals/{id}"),
            json!({ "approve": true }),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "FamilyChanged", "{}", r.text());
    assert_eq!(pips(&s.engine), 0, "nothing installs");
    assert!(s.engine.runs().is_empty(), "nothing runs");
    assert!(
        !s.models
            .paths
            .home_families()
            .join(ID)
            .join("family.json")
            .exists()
    );
    assert!(
        !s.models
            .paths
            .home_families()
            .join(ID)
            .join("allowed.json")
            .exists(),
        "nothing is allowed"
    );
}

/// While a version is being tried, a newer one is not written over it (the trial and the kept family are the code the
/// user allowed).
#[tokio::test(flavor = "multi_thread")]
async fn a_newer_version_waits_while_a_trial_runs() {
    let s = setup().await;
    let held = format!("{FAMILY_PY}# HOLD_TRIAL\n");
    s.core.post(ROUTE, body(family_json(), &held)).await;
    let list = s.core.get("/api/models/approvals").await.json();
    let id = list["approvals"][0]["id"].as_str().unwrap().to_string();
    let r = s
        .core
        .post(
            &format!("/api/models/approvals/{id}"),
            json!({ "approve": true }),
        )
        .await;
    let job = r.json()["id"].as_str().unwrap().to_string();
    for _ in 0..1500 {
        if !s.engine.runs().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(s.engine.runs().len(), 1, "the trial is running");

    let r = s.core.post(ROUTE, body(family_json(), FAMILY_PY)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["id"], job.as_str(), "the running job answers");
    assert!(r.json()["note"].as_str().unwrap().contains("not saved"));
    let next = s.models.paths.home_families().join(ID).join("next");
    assert_eq!(
        std::fs::read_to_string(next.join("family.py")).unwrap(),
        held
    );

    let c = s
        .core
        .post(&format!("/api/jobs/{job}/cancel"), json!({}))
        .await;
    assert_eq!(c.status, 200, "{}", c.text());
    assert_eq!(job_done(&s.core, &job).await["state"], "cancelled");
}

/// A family runs in the shared engine environment: the engine's own packages are pinned by OVS, so a family may only
/// ask for at least a version of them.
#[tokio::test(flavor = "multi_thread")]
async fn engine_core_packages_take_only_a_lower_bound() {
    let s = setup().await;
    for bad in [
        "diffusers==0.30.0",
        "transformers<5",
        "accelerate~=1.0",
        "huggingface_hub @ https://example.com/hub.whl",
        "numpy!=2.0",
        "safetensors===0.4.0",
        "gguf<=0.10",
        "Huggingface-Hub>=0.30,<1",
    ] {
        let mut f = family_json();
        f["packages"] = json!([{ "name": bad, "licence": "Apache-2.0" }]);
        let r = s.core.post(ROUTE, body(f, FAMILY_PY)).await;
        assert_eq!(r.status, 400, "{bad}: {}", r.text());
        assert!(
            r.text().contains("engine's versions"),
            "{bad}: {}",
            r.text()
        );
    }
    let mut b = body(family_json(), FAMILY_PY);
    b["recipe"]["python"] = json!({ "packages": ["numpy==1.26"] });
    let r = s.core.post(ROUTE, b).await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.text().contains("engine's versions"), "{}", r.text());

    let mut f = family_json();
    f["packages"] = json!([
        { "name": "diffusers>=0.43", "licence": "Apache-2.0" },
        { "name": "transformers", "licence": "Apache-2.0" },
        { "name": "einops==0.8.0", "licence": "MIT" }
    ]);
    let r = s.core.post(ROUTE, body(f, FAMILY_PY)).await;
    assert_eq!(r.status, 409, "a lower bound, or none: {}", r.text());
}

/// Ids, part names and files that could reach outside their folders, and GPL in any term of a licence, are refused.
#[tokio::test(flavor = "multi_thread")]
async fn paths_ids_and_licences_are_checked() {
    let s = setup().await;
    let mut cases: Vec<(Value, &str)> = Vec::new();
    let mut hf = body(family_json(), FAMILY_PY);
    hf["family"]["id"] = json!("hf--acme--mine");
    hf["recipe"]["id"] = json!("hf--acme--mine");
    hf["recipe"]["family"] = json!("hf--acme--mine");
    cases.push((hf, "hf--"));
    for file in ["../evil-Q4.gguf", "C:/evil-Q4.gguf", "/evil-Q4.gguf"] {
        let mut f = family_json();
        f["parts"]["transformer"]["variants"][1]["file"] = json!(file);
        f["parts"]["transformer"]["variants"][1]["files"]["allow"] = json!(["*"]);
        cases.push((body(f, FAMILY_PY), "file"));
    }
    for part in ["shared", "..", "a/b"] {
        let mut f = family_json();
        let vae = f["parts"]["vae"].clone();
        f["parts"][part] = vae;
        cases.push((body(f, FAMILY_PY), "part"));
    }
    let mut gpl = family_json();
    gpl["packages"] = json!([{ "name": "somepkg", "licence": "LGPL-2.1 AND GPL-3.0" }]);
    cases.push((body(gpl, FAMILY_PY), "GPL"));
    for (b, words) in cases {
        let r = s.core.post(ROUTE, b.clone()).await;
        assert_eq!(r.status, 400, "{words}: {}", r.text());
        assert!(r.text().contains(words), "{words}: {}", r.text());
    }
    let mut lgpl = family_json();
    lgpl["packages"] = json!([{ "name": "somepkg", "licence": "LGPL-2.1-or-later" }]);
    let r = s.core.post(ROUTE, body(lgpl, FAMILY_PY)).await;
    assert_eq!(r.status, 409, "LGPL is fine: {}", r.text());
}

/// A trial with `fresh` reads the family's code anew even when the engine lives on between two trials and nothing is
/// installed between them.
#[tokio::test(flavor = "multi_thread")]
async fn a_fresh_trial_reads_changed_code_in_a_live_engine() {
    use ovs_core::models::engine::RunWith;
    use ovs_core::models::trial::{self, TrialOutcome};
    let s = setup().await;
    s.core.post(ROUTE, body(family_json(), FAMILY_PY)).await;
    assert_eq!(approve_first(&s.core).await["result"]["works"], true);
    // A version being made, tried twice in the same live engine with its code changed in between.
    let paths = s.models.paths.clone();
    let fam_dir = paths.home_families().join(ID);
    let next = fam_dir.join("next");
    std::fs::create_dir_all(&next).unwrap();
    std::fs::copy(fam_dir.join("family.json"), next.join("family.json")).unwrap();
    std::fs::write(next.join("family.py"), format!("{FAMILY_PY}# FAIL_TRIAL\n")).unwrap();
    let mut f: ovs_core::models::family::Family =
        serde_json::from_slice(&std::fs::read(next.join("family.json")).unwrap()).unwrap();
    f.dir = next.clone();
    let r = s.models.recipe(ID).unwrap();
    let pips_before = pips(&s.engine);
    let jobs = ovs_core::Jobs::new(None);
    let (m, f2, r2, next2) = (s.models.clone(), f.clone(), r.clone(), next.clone());
    let job = jobs.add(ovs_core::JobSpec::new(
        "test",
        "two trials",
        false,
        move |ctx| async move {
            let inputs = trial::inputs("image");
            let how = |fresh| RunWith {
                family: Some(&f2),
                only: None,
                force: None,
                fresh,
                addons: &[],
            };
            let first = trial::trial_with(&m, &ctx, &r2, &inputs, how(false)).await;
            std::fs::write(next2.join("family.py"), FAMILY_PY).unwrap();
            let second = trial::trial_with(&m, &ctx, &r2, &inputs, how(true)).await;
            Ok(json!({
                "first": first == TrialOutcome::Ok,
                "second": second == TrialOutcome::Ok,
            }))
        },
    ));
    let mut done = None;
    for _ in 0..1500 {
        let j = jobs.get(&job.id).unwrap();
        if !j.state.is_live() {
            done = Some(j);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let done = serde_json::to_value(done.expect("the job ended")).unwrap();
    assert_eq!(done["result"]["first"], false, "{done}");
    assert_eq!(done["result"]["second"], true, "the new code ran: {done}");
    assert_eq!(pips(&s.engine), pips_before, "nothing installed between");
    let runs = s.engine.runs();
    let (a, b) = (&runs[runs.len() - 2], &runs[runs.len() - 1]);
    assert_ne!(a.0, b.0, "a fresh engine");
}

// --- Fix round 2 ----------------------------------------------------------------------------------------------------

/// A family's packages are packages from PyPI by name: no other spelling of an engine package, URL, git source, path
/// or file gets past the check.
#[tokio::test(flavor = "multi_thread")]
async fn family_packages_are_named_packages_only() {
    let s = setup().await;
    for (bad, words) in [
        ("huggingface__hub==0.20", "engine's versions"),
        ("huggingface-_hub==0.20", "engine's versions"),
        ("Diffusers.-_==0.30", "engine's versions"),
        (
            "https://example.com/numpy-1.26.0-cp312-win_amd64.whl",
            "by name",
        ),
        (
            "git+https://github.com/huggingface/diffusers@v0.30.0",
            "by name",
        ),
        ("./x", "by name"),
        ("../x", "by name"),
        ("C:/x.whl", "by name"),
        (r"\\server\share\x.whl", "by name"),
        ("numpy-1.26.0-cp312-win_amd64.whl", "by name"),
        ("einops @ https://example.com/einops.whl", "by name"),
        ("einops.tar.gz", "by name"),
    ] {
        let mut f = family_json();
        f["packages"] = json!([{ "name": bad, "licence": "MIT" }]);
        let r = s.core.post(ROUTE, body(f, FAMILY_PY)).await;
        assert_eq!(r.status, 400, "{bad}: {}", r.text());
        assert!(r.text().contains(words), "{bad}: {}", r.text());
        let mut b = body(family_json(), FAMILY_PY);
        b["recipe"]["python"] = json!({ "packages": [bad] });
        let r = s.core.post(ROUTE, b).await;
        assert_eq!(r.status, 400, "recipe {bad}: {}", r.text());
    }
}

/// An agent family's packages install under constraints holding every package the engine environment has now (the
/// engine's own and those shipped families use, e.g. timm, einops, kornia, ftfy), so nothing they pull in can move
/// one; it may only add packages. One that needs other versions fails and says why.
#[tokio::test(flavor = "multi_thread")]
async fn agent_family_packages_keep_the_engines_versions() {
    let s = setup().await;
    let mut f = family_json();
    f["packages"] = json!([
        { "name": "diffusers>=0.43", "licence": "Apache-2.0" },
        { "name": "einops", "licence": "MIT" }
    ]);
    s.core.post(ROUTE, body(f, FAMILY_PY)).await;
    assert_eq!(approve_first(&s.core).await["result"]["works"], true);
    let c = s.engine.constraints.lock().unwrap().clone();
    assert_eq!(c.len(), 1, "the packages install with constraints: {c:?}");
    let lines: Vec<&str> = c[0].lines().map(str::trim).collect();
    assert!(lines.contains(&"diffusers==0.43.0"), "{lines:?}");
    assert!(lines.contains(&"numpy==2.1.0"), "{lines:?}");
    assert!(lines.contains(&"torch==2.7.0+cu128"), "{lines:?}");
    assert!(lines.contains(&"transformers==5.0.0"), "{lines:?}");
    assert!(lines.contains(&"Pillow==10.0.0"), "{lines:?}");
    assert!(lines.contains(&"huggingface-hub==1.2.0"), "{lines:?}");
    // What shipped families need beside the engine's own packages is held too: every installed package, exactly.
    assert!(lines.contains(&"requests==2.32.0"), "{lines:?}");
    assert!(lines.contains(&"timm==1.0.15"), "{lines:?}");
    assert!(lines.contains(&"ftfy==6.3.1"), "{lines:?}");
    assert_eq!(
        lines.iter().filter(|l| !l.is_empty()).count(),
        FREEZE.lines().count(),
        "{lines:?}"
    );

    let s = setup().await;
    let mut f = family_json();
    f["packages"] = json!([{ "name": "needs-old-diffusers", "licence": "MIT" }]);
    s.core.post(ROUTE, body(f, FAMILY_PY)).await;
    let j = approve_first(&s.core).await;
    assert_eq!(j["result"]["works"], false, "{j}");
    assert!(
        j["result"]["error"].as_str().unwrap().contains("engine's"),
        "{j}"
    );
}

/// The trial and the kept family are the bytes the user allowed, whatever happens to next/ once the job started.
#[tokio::test(flavor = "multi_thread")]
async fn the_trial_and_the_kept_family_are_the_approved_bytes() {
    let s = setup().await;
    s.core.post(ROUTE, body(family_json(), FAMILY_PY)).await;
    let list = s.core.get("/api/models/approvals").await.json();
    let id = list["approvals"][0]["id"].as_str().unwrap().to_string();
    let r = s
        .core
        .post(
            &format!("/api/models/approvals/{id}"),
            json!({ "approve": true }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    // Changed on disk behind OVS's back once the job started.
    let next = s.models.paths.home_families().join(ID).join("next");
    let other = format!("{FAMILY_PY}# not what the user allowed\n");
    std::fs::write(next.join("family.py"), &other).unwrap();
    let j = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["result"]["works"], true, "{j}");
    let runs = s.engine.runs();
    assert_eq!(runs[0].2, FAMILY_PY, "the trial ran the approved code");
    assert!(
        !PathBuf::from(&runs[0].1).ends_with("next"),
        "{}",
        runs[0].1
    );
    assert_eq!(
        std::fs::read_to_string(s.models.paths.home_families().join(ID).join("family.py")).unwrap(),
        FAMILY_PY,
        "the approved code is kept"
    );
}

// --- Fix round 3 ----------------------------------------------------------------------------------------------------

/// The family's install for a freeze answer `text` (exit `code`): the job's result and the constraint files it used.
async fn installed_with_freeze(text: &str, code: i32) -> (Value, Vec<String>) {
    let s = setup().await;
    *s.engine.freeze.lock().unwrap() = Some((text.to_string(), code));
    s.core.post(ROUTE, body(family_json(), FAMILY_PY)).await;
    let j = approve_first(&s.core).await;
    let c = s.engine.constraints.lock().unwrap().clone();
    (j, c)
}

/// The engine's versions are held or nothing installs: a freeze that fails, says nothing, or shows any package
/// installed from a file, a URL or as an editable (`-e`) one (a version OVS cannot hold) stops the install before the
/// family's packages go in.
#[tokio::test(flavor = "multi_thread")]
async fn without_the_engines_versions_nothing_installs() {
    for (text, code) in [
        (FREEZE, 1),
        ("", 0),
        (
            "diffusers==0.43.0\ntorch @ file:///C:/wheels/torch-2.7.0.whl\n",
            0,
        ),
        (
            "diffusers==0.43.0\ntimm @ https://example.com/timm-1.0.15-py3-none-any.whl\ntorch==2.7.0+cu128\n",
            0,
        ),
        (
            "diffusers==0.43.0\n-e file:///C:/src/kornia\ntorch==2.7.0+cu128\n",
            0,
        ),
        (
            "-e git+https://github.com/huggingface/diffusers@abc#egg=diffusers\ntorch==2.7.0+cu128\n",
            0,
        ),
    ] {
        let (j, c) = installed_with_freeze(text, code).await;
        assert_eq!(j["result"]["works"], false, "{text:?} {code}: {j}");
        assert!(
            j["result"]["error"].as_str().unwrap().contains("engine"),
            "{j}"
        );
        assert!(c.is_empty(), "no package install ran: {c:?}");
    }
}

/// huggingface_hub is held only when it already meets OVS's own requirement (else that requirement upgrades it).
#[tokio::test(flavor = "multi_thread")]
async fn an_old_huggingface_hub_is_not_held() {
    let (j, c) = installed_with_freeze(
        "diffusers==0.43.0\nhuggingface_hub==0.36.0\ntorch==2.7.0+cu128\n",
        0,
    )
    .await;
    assert_eq!(j["result"]["works"], true, "{j}");
    assert!(!c[0].to_lowercase().contains("huggingface"), "{:?}", c[0]);
    assert!(c[0].contains("diffusers==0.43.0"), "{:?}", c[0]);
}

/// A family package is a PyPI name, optional extras, then only a version specifier: archives of any kind and
/// environment markers are refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_package_is_a_name_and_a_version_only() {
    let s = setup().await;
    for bad in [
        "x.tar.bz2",
        "x.tar.xz",
        "x.tar.zst",
        "x.tbz",
        "x.txz",
        "x.tar",
        "x.tlz",
        "einops; python_version > '3.8'",
        "einops==0.8 ; sys_platform == 'win32'",
        "einops==0.8 # comment",
        "-",
        "einops[x]]==1",
    ] {
        let mut f = family_json();
        f["packages"] = json!([{ "name": bad, "licence": "MIT" }]);
        let r = s.core.post(ROUTE, body(f, FAMILY_PY)).await;
        assert_eq!(r.status, 400, "{bad}: {}", r.text());
    }
    let mut f = family_json();
    f["packages"] = json!([
        { "name": "einops[torch]>=0.8,<1", "licence": "MIT" },
        { "name": "zope.interface~=6.0", "licence": "ZPL-2.1" },
        { "name": "diffusers[torch] >= 0.43", "licence": "Apache-2.0" }
    ]);
    let r = s.core.post(ROUTE, body(f, FAMILY_PY)).await;
    assert_eq!(r.status, 409, "{}", r.text());
}

/// The yes is checked against the copy the job will run: a version changed after the question leaves no copy behind.
#[tokio::test(flavor = "multi_thread")]
async fn a_changed_version_leaves_no_copy() {
    let s = setup().await;
    s.core.post(ROUTE, body(family_json(), FAMILY_PY)).await;
    let fam = s.models.paths.home_families().join(ID);
    std::fs::write(
        fam.join("next").join("example.json"),
        "{\"prompt\": \"a dog\"}",
    )
    .unwrap();
    let list = s.core.get("/api/models/approvals").await.json();
    let id = list["approvals"][0]["id"].as_str().unwrap().to_string();
    let r = s
        .core
        .post(
            &format!("/api/models/approvals/{id}"),
            json!({ "approve": true }),
        )
        .await;
    assert_eq!(r.json()["error"]["code"], "FamilyChanged", "{}", r.text());
    assert!(!fam.join("trying").exists());
}

/// A family whose trial never passed is in the model library as not working yet, with its last error; Remove clears
/// what it left: the version being made, what the user allowed, the install marker and what it downloaded.
#[tokio::test(flavor = "multi_thread")]
async fn a_family_that_never_worked_is_listed_and_can_be_removed() {
    let s = setup().await;
    let broken = format!("{FAMILY_PY}# FAIL_TRIAL\n");
    s.core.post(ROUTE, body(family_json(), &broken)).await;
    assert_eq!(approve_first(&s.core).await["result"]["works"], false);

    let store = s
        .core
        .get("/api/models/store?source=installed")
        .await
        .json();
    let card = store["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == ID)
        .cloned()
        .unwrap_or_else(|| panic!("listed: {store}"));
    assert_eq!(card["agentState"], "notWorkingYet", "{card}");
    assert_eq!(card["source"], "agent", "{card}");
    assert_eq!(card["name"], "Tiny DiT", "{card}");
    assert!(
        card["agentError"]
            .as_str()
            .unwrap_or_default()
            .contains("NameError"),
        "{card}"
    );

    // What the fetch left in the Hugging Face cache (no other model uses it).
    let cache = s
        .models
        .paths
        .models()
        .join("hf")
        .join("hub")
        .join("models--acme--tiny-dit");
    std::fs::create_dir_all(cache.join("blobs")).unwrap();
    let r = s
        .core
        .api("DELETE", &format!("/api/models/{ID}"), None)
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(!s.models.paths.home_families().join(ID).exists());
    assert!(!s.models.paths.marker(ID).exists());
    assert!(!cache.exists());
    let store = s
        .core
        .get("/api/models/store?source=installed")
        .await
        .json();
    assert!(
        !store["cards"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == ID),
        "{store}"
    );
}

/// A family that works has its one card (working), never a second "not working yet" one.
#[tokio::test(flavor = "multi_thread")]
async fn a_working_family_has_one_card() {
    let s = setup().await;
    s.core.post(ROUTE, body(family_json(), FAMILY_PY)).await;
    assert_eq!(approve_first(&s.core).await["result"]["works"], true);
    let store = s
        .core
        .get("/api/models/store?source=installed")
        .await
        .json();
    let mine: Vec<_> = store["cards"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["id"] == ID)
        .collect();
    assert_eq!(mine.len(), 1, "one card: {store}");
    assert_eq!(mine[0]["agentState"], "working", "{store}");
}

/// Remove waits for the family's own trial: while its job runs, it is refused (Busy) and nothing is deleted.
#[tokio::test(flavor = "multi_thread")]
async fn a_family_being_tried_is_not_removed() {
    let s = setup().await;
    let held = format!("{FAMILY_PY}# HOLD_TRIAL\n");
    s.core.post(ROUTE, body(family_json(), &held)).await;
    let list = s.core.get("/api/models/approvals").await.json();
    let id = list["approvals"][0]["id"].as_str().unwrap().to_string();
    let r = s
        .core
        .post(
            &format!("/api/models/approvals/{id}"),
            json!({ "approve": true }),
        )
        .await;
    let job = r.json()["id"].as_str().unwrap().to_string();
    for _ in 0..1500 {
        if !s.engine.runs().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let r = s
        .core
        .api("DELETE", &format!("/api/models/{ID}"), None)
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "Busy", "{}", r.text());
    assert!(
        r.text().contains("being installed and tried"),
        "{}",
        r.text()
    );
    assert!(
        s.models
            .paths
            .home_families()
            .join(ID)
            .join("next")
            .is_dir()
    );
    s.core
        .post(&format!("/api/jobs/{job}/cancel"), json!({}))
        .await;
    job_done(&s.core, &job).await;
}

// --- Final review fixes ---------------------------------------------------------------------------------------------

/// A working agent family whose install did not record one of its packages gets it before a run, under the same
/// constraints as its install (every installed package held); when they cannot be read, nothing installs.
#[tokio::test(flavor = "multi_thread")]
async fn packages_added_before_a_run_keep_the_engines_versions() {
    for freeze_ok in [true, false] {
        let s = setup().await;
        let mut f = family_json();
        f["packages"] = json!([
            { "name": "diffusers>=0.43", "licence": "Apache-2.0" },
            { "name": "einops", "licence": "MIT" }
        ]);
        s.core.post(ROUTE, body(f, FAMILY_PY)).await;
        assert_eq!(approve_first(&s.core).await["result"]["works"], true);
        // An install that did not record einops.
        let at = s.models.paths.marker(ID);
        let mut marker: Value =
            serde_json::from_str(&std::fs::read_to_string(&at).unwrap()).unwrap();
        let kept: Vec<Value> = marker["packages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| *p != "einops")
            .cloned()
            .collect();
        marker["packages"] = json!(kept);
        std::fs::write(&at, marker.to_string()).unwrap();
        if !freeze_ok {
            *s.engine.freeze.lock().unwrap() = Some((FREEZE.to_string(), 1));
        }
        let before = s.engine.constraints.lock().unwrap().len();
        let einops_installs = |e: &Fake| {
            e.calls()
                .iter()
                .filter(|c| {
                    c.1.first().map(String::as_str) == Some("pip")
                        && c.1.iter().any(|a| a == "einops")
                })
                .count()
        };
        let einops_before = einops_installs(&s.engine);

        let dir = s.core.tmp.path().join("proj");
        s.core
            .post(
                "/api/project/create",
                json!({"dir": dir.to_string_lossy(), "name": "P"}),
            )
            .await;
        let g = s
            .core
            .post(
                "/api/generate",
                json!({"model": ID, "inputs": {"prompt": "a cat"}}),
            )
            .await;
        assert_eq!(g.status, 200, "{}", g.text());
        let j = job_done(&s.core, g.json()["id"].as_str().unwrap()).await;
        let c = s.engine.constraints.lock().unwrap().clone();
        if freeze_ok {
            assert_eq!(j["state"], "done", "{j}");
            assert_eq!(
                c.len(),
                before + 1,
                "the added package installs with constraints: {c:?}"
            );
            let lines: Vec<&str> = c[before].lines().map(str::trim).collect();
            assert!(lines.contains(&"diffusers==0.43.0"), "{lines:?}");
            assert!(lines.contains(&"timm==1.0.15"), "{lines:?}");
        } else {
            assert_eq!(j["state"], "failed", "{j}");
            assert!(j["error"].to_string().contains("engine"), "{j}");
            assert_eq!(c.len(), before, "{c:?}");
            assert_eq!(
                einops_installs(&s.engine),
                einops_before,
                "nothing installed"
            );
        }
    }
}

/// A part named "." is refused like ".." (it names the folder it is in).
#[tokio::test(flavor = "multi_thread")]
async fn a_part_named_dot_is_refused() {
    let s = setup().await;
    let mut f = family_json();
    let vae = f["parts"]["vae"].clone();
    f["parts"]["."] = vae;
    let r = s.core.post(ROUTE, body(f, FAMILY_PY)).await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.text().contains("part"), "{}", r.text());
}

/// Removing an agent-made family that works takes all of it: its family folder and its recipe folder too, so it is
/// not listed again and its id is free.
#[tokio::test(flavor = "multi_thread")]
async fn removing_a_working_family_deletes_its_files() {
    let s = setup().await;
    s.core.post(ROUTE, body(family_json(), FAMILY_PY)).await;
    assert_eq!(approve_first(&s.core).await["result"]["works"], true);
    let fam = s.models.paths.home_families().join(ID);
    let rec = s.models.paths.generated_recipes().join(ID);
    assert!(fam.join("family.json").is_file() && rec.join("recipe.json").is_file());
    let r = s
        .core
        .api("DELETE", &format!("/api/models/{ID}"), None)
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(!fam.exists(), "the family folder goes");
    assert!(!rec.exists(), "the recipe folder goes");
    assert!(!s.models.paths.marker(ID).exists());
    assert!(s.models.recipe(ID).is_none());
    let store = s
        .core
        .get("/api/models/store?source=installed")
        .await
        .json();
    assert!(
        !store["cards"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == ID),
        "{store}"
    );
}
