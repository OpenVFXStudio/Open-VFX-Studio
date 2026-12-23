//! Generating with a look (stage 3b, Decisions 2 to 5): `POST /api/generate {look, withoutMissing?}` runs the look's
//! model with its add-ons, references (imported into the project once), defaults under the request's inputs and its
//! style joined around the prompt. The first generation with a look in a project pins it in the same undoable step as
//! the asset; later ones run the pinned version and variants; `POST /api/looks/{id}/update` moves the pin. A fake
//! spawner plays the engine and keeps every request it got; no Python or GPU is used. The home, the projects and the
//! models sit in folders named with spaces and Korean.
use crate::common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use ovs_core::models::Models;
use ovs_core::models::recipe_card::family_version;
use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;

/// A 1×1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

const BASE: &str = "acme/base-model";
const SHA_WEIGHT: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const ADDON_REV: &str = "f332072aa78be7aecdf3ee76d5c247082da564a6";
/// The seed the fake engine picks when it is given none.
const ENGINE_SEED: i64 = 1_234_567;
const RUNNER_REV: &str = "0123456789abcdef0123456789abcdef01234567";

fn versions() -> Value {
    json!({"python": "3.12.4", "torch": "2.7.0+cu128", "diffusers": "0.36.0", "transformers": "5.0.0", "cuda": "12.8"})
}

/// Plays the engine; keeps every request; reports the versions in `versions`. A run whose prompt is `hold` waits for
/// a permit of `gate` before it answers.
#[derive(Clone)]
struct Fake {
    got: Arc<Mutex<Vec<Value>>>,
    versions: Arc<Mutex<Value>>,
    gate: Arc<tokio::sync::Semaphore>,
}

struct FakeChild {
    exit: Option<tokio::sync::oneshot::Receiver<i32>>,
    kill: CancellationToken,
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
        self.kill.cancel();
        Ok(())
    }
}

async fn say(out: &mut tokio::io::DuplexStream, v: Value) {
    let _ = out.write_all(format!("{v}\n").as_bytes()).await;
}

/// One picture; the seed it was given (else its own); the variants it was told to load; the versions.
fn family_result(req: &Value, versions: &Value) -> Value {
    let dir = PathBuf::from(req["out"].as_str().unwrap());
    std::fs::write(dir.join("image.png"), PNG).unwrap();
    let variants: serde_json::Map<String, Value> = req["pick"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(part, c)| (part.clone(), c["variant"].clone()))
        .collect();
    let seed = req["inputs"]["seed"].as_i64().unwrap_or(ENGINE_SEED);
    json!({"kind": "image", "files": ["image.png"], "seed": seed, "variants": variants, "engine": versions})
}

async fn play_engine(
    stdin: tokio::io::DuplexStream,
    mut out: tokio::io::DuplexStream,
    done: tokio::sync::oneshot::Sender<i32>,
    kill: CancellationToken,
    fake: Fake,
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
        fake.got.lock().unwrap().push(req.clone());
        let id = req["id"].clone();
        match req["op"].as_str().unwrap_or_default() {
            "run" => {
                if req["inputs"]["prompt"] == "hold" {
                    tokio::select! {
                        p = fake.gate.acquire() => p.unwrap().forget(),
                        () = kill.cancelled() => break 137,
                    }
                }
                let v = fake.versions.lock().unwrap().clone();
                say(
                    &mut out,
                    json!({"id": id, "result": family_result(&req, &v)}),
                )
                .await
            }
            "cancel" => {}
            "status" => {
                say(
                    &mut out,
                    json!({"status": {"parts": [], "vramFreeGb": null, "ramGb": 16.0}}),
                )
                .await
            }
            "unload" => say(&mut out, json!({"unloaded": true})).await,
            "quit" => break 0,
            _ => {}
        }
    };
    drop(out);
    let _ = done.send(code);
}

impl Spawner for Fake {
    fn spawn(&self, spec: &SpawnSpec) -> std::io::Result<Spawned> {
        let args: Vec<String> = spec
            .args
            .iter()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        let is_engine = args.last().is_some_and(|a| a == "engine");
        let is_runner = args.iter().any(|a| a == "generate");
        let (mut out_w, out_r) = tokio::io::duplex(1 << 16);
        let (_err_w, err_r) = tokio::io::duplex(1 << 16);
        let (in_w, mut in_r) = tokio::io::duplex(1 << 16);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let kill = CancellationToken::new();
        if is_engine {
            tokio::spawn(play_engine(in_r, out_w, tx, kill.clone(), self.clone()));
        } else if is_runner {
            // A runner model's own process: the job on stdin (kept as op "generate"), one picture.
            let fake = self.clone();
            tokio::spawn(async move {
                let mut stdin = String::new();
                let _ = in_r.read_to_string(&mut stdin).await;
                let mut job: Value = serde_json::from_str(&stdin).unwrap();
                job["op"] = json!("generate");
                fake.got.lock().unwrap().push(job.clone());
                let dir = PathBuf::from(job["out"].as_str().unwrap());
                std::fs::write(dir.join("image.png"), PNG).unwrap();
                let seed = job["inputs"]["seed"].as_i64().unwrap_or(ENGINE_SEED);
                let v = fake.versions.lock().unwrap().clone();
                let result =
                    json!({"kind": "image", "files": ["image.png"], "seed": seed, "engine": v});
                let _ = out_w
                    .write_all(format!("{}\n", json!({"result": result})).as_bytes())
                    .await;
                drop(out_w);
                let _ = tx.send(0);
            });
        } else {
            // pip, nvidia-smi and anything else: done, nothing said.
            drop(out_w);
            let _ = tx.send(0);
        }
        Ok(Spawned {
            stdin: Some(Box::new(in_w)),
            stdout: Some(Box::new(out_r)),
            stderr: Some(Box::new(err_r)),
            child: Box::new(FakeChild {
                exit: Some(rx),
                kill,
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

fn system() -> ovs_core::models::sysinfo::SystemInfo {
    ovs_core::models::sysinfo::SystemInfo {
        os: crate::common::nvidia_pc().os.to_string(),
        gpu: ovs_core::models::gpu::Gpu {
            vendor: "nvidia".into(),
            name: "NVIDIA Test GPU".into(),
            vram_gb: 32.0,
        },
        ram_gb: 64.0,
        free_disk_gb: 300.0,
    }
}

/// `again-test` (a family model taking every kind of add-on, z-image's parts) and `ref-test` (the same with a picture
/// input), in a folder named with a space and Korean.
fn model_root() -> Tmp {
    let root = Tmp::new("ovs-again 다시-");
    let z = include_str!("../../../recipes/z-image-turbo/recipe.json");
    let zf = include_str!("../../../families/z-image-turbo/family.json");
    let fd = root.path().join("families").join("again-fam");
    std::fs::create_dir_all(&fd).unwrap();
    let mut f: Value = serde_json::from_str(zf).unwrap();
    f["id"] = json!("again-fam");
    f["addons"] = json!({"base": [BASE], "lora": true, "controlnet": true, "ipadapter": true});
    f["pipeline"] = json!("diffusers:StableDiffusionXLPipeline");
    std::fs::write(fd.join("family.json"), f.to_string()).unwrap();
    std::fs::write(fd.join("family.py"), "# the again test family\n").unwrap();
    for (id, name, extra_input) in [
        ("again-test", "Again Test", None),
        (
            "ref-test",
            "Ref Test",
            Some(
                json!({"id": "picture", "type": "asset", "label": "Picture", "accepts": ["image"], "required": true}),
            ),
        ),
    ] {
        let mut r: Value = serde_json::from_str(z).unwrap();
        r["id"] = json!(id);
        r["name"] = json!(name);
        r["family"] = json!("again-fam");
        r["repo"] = json!(BASE);
        if let Some(i) = extra_input {
            r["inputs"].as_array_mut().unwrap().push(i);
        }
        let rd = root.path().join("recipes").join(id);
        std::fs::create_dir_all(&rd).unwrap();
        std::fs::write(rd.join("recipe.json"), r.to_string()).unwrap();
    }
    let rd = root.path().join("recipes").join("runner-test");
    std::fs::create_dir_all(&rd).unwrap();
    std::fs::write(
        rd.join("recipe.json"),
        json!({
            "id": "runner-test", "name": "Runner", "kind": "image", "output": "image", "python": {"packages": []},
            "capabilities": ["text-to-image"], "summary": "x", "license": "mit", "commercial": true, "reviewed": true,
            "vramGb": 1, "diskGb": 1, "runner": "diffusers", "repo": "acme/runner", "revision": RUNNER_REV,
            "inputs": [
                {"id": "prompt", "type": "text", "label": "Prompt", "required": true},
                {"id": "seed", "type": "integer", "label": "Seed", "min": 0, "max": 2147483647}
            ]
        })
        .to_string(),
    )
    .unwrap();
    root
}

/// Every variant of every part installed but those `without` names (part, variant).
fn install(m: &Models, id: &str, without: &[(&str, &str)]) {
    let marker = m.paths.marker(id);
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    let mut variants = json!({"text_encoder": ["bf16", "fp8"], "transformer": ["bf16", "fp8", "q8", "q6", "q4"], "vae": ["bf16"]});
    for (part, v) in without {
        variants[*part].as_array_mut().unwrap().retain(|x| x != *v);
    }
    let packages = json!([
        "diffusers>=0.43",
        "transformers>=5",
        "accelerate>=1.16",
        "sentencepiece",
        "pillow",
        "gguf",
        "peft>=0.17"
    ]);
    std::fs::write(
        &marker,
        json!({"id": id, "packages": packages, "files": [], "variants": variants, "at": 1})
            .to_string(),
    )
    .unwrap();
    let py = m.paths.python();
    std::fs::create_dir_all(py.parent().unwrap()).unwrap();
    std::fs::write(&py, "").unwrap();
}

fn put_addon(m: &Models, id: &str, kind: &str, extra: Value) {
    let mut v = json!({
        "id": id, "name": format!("Name of {id}"), "kind": kind, "base": [BASE], "source": "huggingface",
        "repo": "org/name", "revision": ADDON_REV,
        "files": [{"path": "a.safetensors", "sha256": SHA_WEIGHT, "bytes": 1000}],
        "weight": "a.safetensors", "licence": "apache-2.0", "adult": false, "trigger": [], "installedAt": 1
    });
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    let dir = m.paths.addons().join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("addon.json"), v.to_string()).unwrap();
}

struct Bench {
    core: Core,
    m: Arc<Models>,
    fake: Fake,
    _root: Tmp,
}

/// The models installed, a project (in a folder named with a space and Korean) holding the picture `ref` and the pose
/// map `map` made from it; the add-ons `style` (LoRA) and `openpose` (ControlNet).
async fn bench() -> Bench {
    let root = model_root();
    let home = Tmp::new("ovs-home 홈-");
    let fake = Fake {
        got: Arc::new(Mutex::new(Vec::new())),
        versions: Arc::new(Mutex::new(versions())),
        gate: Arc::new(tokio::sync::Semaphore::new(0)),
    };
    let m = Arc::new(crate::common::models(
        root.path().join("recipes"),
        PathBuf::from("engine"),
        home.path().to_path_buf(),
        Arc::new(fake.clone()),
        Arc::new(NoFetch),
        Some(system().gpu),
    ));
    m.set_system_for_tests(Some(system()));
    for id in ["again-test", "ref-test", "runner-test"] {
        install(&m, id, &[]);
    }
    put_addon(&m, "style", "lora", json!({}));
    put_addon(
        &m,
        "openpose",
        "controlnet",
        json!({"class": "ControlNetModel"}),
    );
    let uv = m.paths.uv();
    std::fs::create_dir_all(uv.parent().unwrap()).unwrap();
    std::fs::write(&uv, "").unwrap();
    let core = Core::boot_with(Boot {
        home: Some(home),
        models: Some(m.clone()),
        ..Default::default()
    })
    .await;
    let proj = core.tmp.path().join("내 프로젝트");
    let r = core
        .api(
            "POST",
            "/api/project/create",
            Some(json!({"dir": proj.to_string_lossy(), "name": "P"})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    std::fs::create_dir_all(proj.join("media")).unwrap();
    std::fs::write(proj.join("media").join("ref.png"), PNG).unwrap();
    std::fs::write(proj.join("media").join("map.png"), PNG).unwrap();
    let control = json!({"control": {
        "kind": "pose", "settings": {}, "from": {"asset": "ref"}, "detector": "dwpose",
        "licence": "apache-2.0", "label": {"use": "commercial", "credit": false}
    }});
    let mut map = picture("map", control);
    map["role"] = json!("control");
    map["of"] = json!("ref");
    let r = core
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": [
                {"op": "addAsset", "asset": picture("ref", json!({}))},
                {"op": "addAsset", "asset": map}
            ]})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    Bench {
        core,
        m,
        fake,
        _root: root,
    }
}

/// An image asset `id` (the file `media/ref.png`) with `meta`.
fn picture(id: &str, meta: Value) -> Value {
    let file = if id == "map" { "map" } else { "ref" };
    json!({
        "id": id, "path": format!("media/{file}.png"), "kind": "image", "durationFrames": 1, "srcFps": 30,
        "width": 1, "height": 1, "hasAudio": false, "vfr": false, "proxy": null, "meta": meta
    })
}

impl Bench {
    async fn end(&self, id: &str) -> Value {
        for _ in 0..1500 {
            let j = self
                .core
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

    /// The asset the job made (it must be done).
    async fn made(&self, job: &Value) -> Value {
        let j = self.end(job["id"].as_str().unwrap()).await;
        assert_eq!(j["state"], "done", "{j}");
        let aid = j["result"]["assets"][0].as_str().unwrap().to_string();
        self.asset(&aid).await
    }

    async fn asset(&self, id: &str) -> Value {
        let p = self.core.get("/api/project").await.json();
        p["project"]["assets"][id].clone()
    }

    fn runs(&self) -> Vec<Value> {
        self.fake
            .got
            .lock()
            .unwrap()
            .iter()
            .filter(|v| v["op"] == "run")
            .cloned()
            .collect()
    }
}

/// `part -> variant` of a run request's pick.
fn picked(run: &Value) -> Value {
    let m: serde_json::Map<String, Value> = run["pick"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(p, c)| (p.clone(), c["variant"].clone()))
        .collect();
    Value::Object(m)
}

fn error(r: &Resp) -> Value {
    r.json()["error"].clone()
}

/// The style of the look's first version.
const STYLE_1: (&str, &str) = ("neon city,", "glowing");

impl Bench {
    /// Saves the look `Neon` (`neon`): again-test with the LoRA `style` at 0.7 and the ControlNet `openpose` at 0.9
    /// guided by a copy of `map`, the style `before`/`after`, the default shape 1:1. `overwrite` makes its next version.
    async fn save_look(&self, before: &str, after: &str, overwrite: bool) -> Value {
        let r = self
            .core
            .post(
                "/api/looks",
                json!({
                    "name": "Neon", "model": "again-test", "overwrite": overwrite,
                    "addons": [{"id": "style", "strength": 0.7}, {"id": "openpose", "strength": 0.9}],
                    "style": {"before": before, "after": after},
                    "references": [{"asset": "map", "addon": "openpose"}],
                    "defaults": {"aspect": "1:1"},
                    "actor": human(),
                }),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    }

    async fn generate(&self, body: Value) -> Resp {
        self.core.post("/api/generate", body).await
    }

    /// Generates with the look `neon` and `prompt` (it must start), and the asset it made.
    async fn with_look(&self, prompt: &str) -> (Value, Value) {
        let r = self
            .generate(json!({"look": "neon", "inputs": {"prompt": prompt}, "actor": human()}))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        let resp = r.json();
        let a = self.made(&resp).await;
        (resp, a)
    }

    async fn project(&self) -> Value {
        self.core.get("/api/project").await.json()["project"].clone()
    }

    async fn pin(&self) -> Value {
        self.project().await["lookPins"]["neon"].clone()
    }

    /// The look `neon` as `GET /api/looks` shows it in the open project.
    async fn listed(&self) -> Value {
        let l = self.core.get("/api/looks").await;
        assert_eq!(l.status, 200, "{}", l.text());
        l.json()
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == "neon")
            .cloned()
            .unwrap()
    }

    async fn ops(&self, ops: Value) {
        let r = self
            .core
            .post("/api/ops", json!({"actor": human(), "ops": ops}))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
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
            .core
            .post("/api/undo", json!({"entryId": e, "actor": human()}))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
    }

    /// The assets imported from a look's references.
    async fn look_refs(&self) -> Vec<Value> {
        self.project().await["assets"]
            .as_object()
            .unwrap()
            .values()
            .filter(|a| a["meta"]["lookRef"].is_object())
            .cloned()
            .collect()
    }

    fn family_version(&self) -> String {
        family_version(&self.m.family("again-fam").unwrap(), &self.m.engine_src)
    }

    /// Creates (and opens) another project, named with a space and Korean.
    async fn new_project(&self, name: &str) -> PathBuf {
        let dir = self.core.tmp.path().join(format!("{name} 프로젝트"));
        let r = self
            .core
            .post(
                "/api/project/create",
                json!({"dir": dir.to_string_lossy(), "name": name}),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        dir
    }
}

fn last_run(b: &Bench) -> Value {
    b.runs().last().cloned().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_first_generation_pins_the_look_in_the_same_undoable_step_as_the_asset() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    assert!(b.pin().await.is_null(), "no pin before the first use");
    // The model is the look's: the request names none.
    let (resp, a) = b.with_look("a cat").await;
    assert_eq!(resp["look"]["id"], "neon", "{resp}");
    assert_eq!(resp["look"]["version"], 1);
    assert_eq!(resp["look"]["pins"], true, "{resp}");
    let run = last_run(&b);
    // Decision 2: the style joined around the user's prompt, single spaces.
    assert_eq!(run["inputs"]["prompt"], "neon city, a cat glowing", "{run}");
    // The look's defaults.
    assert_eq!(run["inputs"]["aspect"], "1:1");
    // Its add-ons, the ControlNet guided by the look's copy of the map, imported into the project.
    let addons = run["inputs"]["addons"].as_array().unwrap();
    assert_eq!(addons.len(), 2, "{run}");
    assert_eq!(addons[0]["id"], "style");
    assert_eq!(addons[0]["strength"], 0.7);
    assert_eq!(addons[1]["id"], "openpose");
    assert_eq!(addons[1]["strength"], 0.9);
    let refs = b.look_refs().await;
    assert_eq!(refs.len(), 1, "{refs:?}");
    let look_ref = &refs[0]["meta"]["lookRef"];
    assert_eq!(look_ref["look"], "neon", "{look_ref}");
    assert_eq!(look_ref["file"], "v1-ref-1.png");
    assert_eq!(look_ref["sha256"].as_str().map(str::len), Some(64));
    let image = addons[1]["image"].as_str().unwrap();
    assert!(
        image
            .replace('\\', "/")
            .ends_with("looks/neon/v1-ref-1.png"),
        "{image}"
    );
    assert!(
        image.contains("내 프로젝트"),
        "a copy inside the project: {image}"
    );
    // The card: the user's own prompt, the look and its style beside it.
    let card = &a["meta"]["recipe"];
    assert_eq!(card["inputs"]["prompt"], "a cat", "{card}");
    assert_eq!(card["look"], json!({"id": "neon", "version": 1}), "{card}");
    assert_eq!(
        card["style"],
        json!({"before": "neon city,", "after": "glowing"})
    );
    assert_eq!(card["addons"][1]["image"], refs[0]["id"]);
    // The pin: the version, the family's version, the variants the run loaded.
    let pin = b.pin().await;
    assert_eq!(pin["version"], 1, "{pin}");
    assert_eq!(pin["familyVersion"], b.family_version());
    assert_eq!(pin["variants"], card["variants"]);
    // Review Focus 4: one undo takes the asset and the pin together.
    let aid = a["id"].as_str().unwrap().to_string();
    b.undo_last().await;
    let p = b.project().await;
    assert!(p["assets"][&aid].is_null(), "the asset went");
    assert!(
        p["lookPins"]["neon"].is_null(),
        "the pin went with it: {}",
        p["lookPins"]
    );
    // The references stay for the next use.
    assert_eq!(b.look_refs().await.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn references_are_imported_once_and_defaults_sit_under_the_request() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    b.with_look("one").await;
    let first = last_run(&b)["inputs"]["addons"][1]["image"].clone();
    // The request's inputs win over the look's defaults; an agent may use a look too.
    let r = b
        .generate(json!({"look": "neon", "inputs": {"prompt": "two", "aspect": "16:9"}, "actor": agent()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["look"]["pins"], false, "pinned already");
    let a = b.made(&r.json()).await;
    let run = last_run(&b);
    assert_eq!(run["inputs"]["aspect"], "16:9", "{run}");
    assert_eq!(a["meta"]["recipe"]["inputs"]["aspect"], "16:9");
    assert_eq!(run["inputs"]["addons"][1]["image"], first, "the same copy");
    assert_eq!(b.look_refs().await.len(), 1, "imported once");
    // The model may be named, but only the look's.
    let r = b
        .generate(json!({"look": "neon", "model": "again-test", "inputs": {"prompt": "x"}, "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    b.made(&r.json()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn later_uses_force_the_pinned_variants_or_say_not_exact() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    b.with_look("first").await;
    // The project pinned other variants than this PC picks.
    let fv = b.family_version();
    b.ops(json!([{"op": "setLookPin", "look": "neon", "pin": {
        "version": 1, "familyVersion": fv,
        "variants": {"text_encoder": "fp8", "transformer": "q4", "vae": "bf16"}
    }}]))
    .await;
    let (_, a) = b.with_look("second").await;
    assert_eq!(
        picked(&last_run(&b)),
        json!({"text_encoder": "fp8", "transformer": "q4", "vae": "bf16"})
    );
    let card = &a["meta"]["recipe"];
    assert!(card.get("notExact").is_none(), "{card}");
    assert!(card.get("approximate").is_none(), "{card}");
    // A pinned variant no longer installed: the best one runs, and the card says so.
    install(&b.m, "again-test", &[("transformer", "q4")]);
    let (resp, a) = b.with_look("third").await;
    assert_eq!(
        picked(&last_run(&b)),
        json!({"text_encoder": "fp8", "transformer": "bf16", "vae": "bf16"})
    );
    assert_eq!(
        a["meta"]["recipe"]["notExact"],
        json!({"transformer": "q4"}),
        "{a}"
    );
    assert_eq!(resp["look"]["notExact"], json!({"transformer": "q4"}));
    // The pin is not moved by a run.
    assert_eq!(b.pin().await["variants"]["transformer"], "q4");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_family_marks_the_result_and_the_look() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    b.with_look("first").await;
    let l = b.listed().await;
    assert_eq!(l["pin"]["version"], 1, "{l}");
    assert_eq!(l["updateAvailable"], false);
    assert_eq!(l["familyChanged"], false);
    let mut pin = b.pin().await;
    pin["familyVersion"] = json!("000000000000");
    b.ops(json!([{"op": "setLookPin", "look": "neon", "pin": pin}]))
        .await;
    let (resp, a) = b.with_look("second").await;
    assert_eq!(a["meta"]["recipe"]["approximate"], "familyChanged", "{a}");
    assert_eq!(resp["look"]["familyChanged"], true, "{resp}");
    assert_eq!(b.listed().await["familyChanged"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn project_a_keeps_its_pin_after_an_update_and_project_b_uses_the_newest() {
    let b = bench().await;
    let a_dir = b.core.tmp.path().join("내 프로젝트");
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    b.with_look("in a").await;
    // The look gets a version 2 with another style.
    let v2 = b.save_look("pastel,", "soft", true).await;
    assert_eq!(v2["version"], 2);
    // A still runs version 1, and the look says an update is there.
    let (_, a) = b.with_look("still a").await;
    assert_eq!(
        last_run(&b)["inputs"]["prompt"],
        "neon city, still a glowing"
    );
    assert_eq!(a["meta"]["recipe"]["look"]["version"], 1);
    let l = b.listed().await;
    assert_eq!(l["pin"]["version"], 1, "{l}");
    assert_eq!(l["updateAvailable"], true);
    // B, which never used it, runs the newest and pins it; its references come from the look, not from A.
    b.new_project("B").await;
    assert!(b.listed().await["pin"].is_null());
    let (_, a) = b.with_look("in b").await;
    assert_eq!(last_run(&b)["inputs"]["prompt"], "pastel, in b soft");
    assert_eq!(a["meta"]["recipe"]["look"]["version"], 2);
    assert_eq!(b.pin().await["version"], 2);
    assert_eq!(b.listed().await["updateAvailable"], false);
    // Back in A: still version 1.
    let r = b
        .core
        .post("/api/project/open", json!({"dir": a_dir.to_string_lossy()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    b.with_look("back in a").await;
    assert_eq!(
        last_run(&b)["inputs"]["prompt"],
        "neon city, back in a glowing"
    );
    // Update moves A's pin to the newest, in one undoable step; an agent may update.
    let r = b
        .core
        .post("/api/looks/neon/update", json!({"actor": agent()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let u = r.json();
    assert_eq!(u["pin"]["version"], 2, "{u}");
    assert_eq!(u["pin"]["familyVersion"], b.family_version());
    assert_eq!(u["updateAvailable"], false);
    let l = b.listed().await;
    assert_eq!(l["pin"]["version"], 2);
    assert_eq!(l["updateAvailable"], false);
    let (_, a) = b.with_look("updated a").await;
    assert_eq!(last_run(&b)["inputs"]["prompt"], "pastel, updated a soft");
    assert_eq!(a["meta"]["recipe"]["look"]["version"], 2);
    // The run after an update records the variants it loaded in the pin.
    assert_eq!(b.pin().await["variants"], a["meta"]["recipe"]["variants"]);
    // Existing assets keep their cards.
    let p = b.project().await;
    let v1_cards = p["assets"]
        .as_object()
        .unwrap()
        .values()
        .filter(|x| x["meta"]["recipe"]["look"]["version"] == 1)
        .count();
    assert_eq!(v1_cards, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn update_is_one_undoable_step_and_needs_a_pin() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    let r = b
        .core
        .post("/api/looks/neon/update", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 409, "nothing to update: {}", r.text());
    assert_eq!(error(&r)["code"], "LookNotPinned");
    let r = b
        .core
        .post("/api/looks/nope/update", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
    b.with_look("first").await;
    b.save_look("pastel,", "soft", true).await;
    let r = b
        .core
        .post("/api/looks/neon/update", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(b.pin().await["version"], 2);
    b.undo_last().await;
    let pin = b.pin().await;
    assert_eq!(pin["version"], 1, "{pin}");
    assert!(pin["variants"].is_object(), "{pin}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_addon_is_refused_unless_without_missing() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    std::fs::remove_dir_all(b.m.paths.addons().join("style")).unwrap();
    let r = b
        .generate(json!({"look": "neon", "inputs": {"prompt": "x"}, "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let e = error(&r);
    assert_eq!(e["code"], "LookAddonMissing", "{e}");
    assert_eq!(e["whyCode"], "lookAddonMissing");
    assert_eq!(e["addon"], "style");
    assert_eq!(e["look"], "neon");
    assert!(b.runs().is_empty(), "nothing ran");
    assert!(b.look_refs().await.is_empty(), "nothing imported");
    let r = b
        .generate(json!({"look": "neon", "inputs": {"prompt": "x"}, "withoutMissing": true, "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["look"]["without"], json!(["style"]));
    let a = b.made(&r.json()).await;
    let run = last_run(&b);
    let addons = run["inputs"]["addons"].as_array().unwrap();
    assert_eq!(addons.len(), 1, "{run}");
    assert_eq!(addons[0]["id"], "openpose");
    let card = &a["meta"]["recipe"];
    assert_eq!(card["addons"].as_array().unwrap().len(), 1, "{card}");
    assert_eq!(card["look"]["without"], json!(["style"]), "{card}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_model_another_model_or_no_such_look_is_refused() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    let r = b
        .generate(json!({"look": "neon", "model": "ref-test", "inputs": {"prompt": "x"}, "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let e = error(&r);
    assert_eq!(e["code"], "LookOtherModel", "{e}");
    assert_eq!(e["model"], "again-test");
    let r = b
        .generate(json!({"look": "nope", "inputs": {"prompt": "x"}, "actor": human()}))
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
    assert_eq!(error(&r)["code"], "LookNotFound");
    // No model and no look.
    let r = b
        .generate(json!({"inputs": {"prompt": "x"}, "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = b
        .generate(json!({"model": "again-test", "inputs": {"prompt": "x"}, "withoutMissing": true, "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "withoutMissing is for a look: {}", r.text());
    std::fs::remove_file(b.m.paths.marker("again-test")).unwrap();
    let r = b
        .generate(json!({"look": "neon", "inputs": {"prompt": "x"}, "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let e = error(&r);
    assert_eq!(e["code"], "ModelNotInstalled", "{e}");
    assert_eq!(e["whyCode"], "modelNotInstalled");
    assert_eq!(e["model"], "again-test");
    assert!(
        e["message"].as_str().unwrap().contains("Install"),
        "the install hint: {e}"
    );
    assert!(b.runs().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pin_naming_a_version_that_is_gone_runs_the_newest_with_a_note() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    b.ops(json!([{"op": "setLookPin", "look": "neon", "pin": {"version": 7}}]))
        .await;
    let (resp, a) = b.with_look("x").await;
    assert_eq!(resp["look"]["version"], 1, "{resp}");
    assert_eq!(resp["look"]["note"], "pinnedVersionGone");
    let card = &a["meta"]["recipe"];
    assert_eq!(card["look"]["version"], 1, "{card}");
    assert_eq!(card["look"]["note"], "pinnedVersionGone");
    assert_eq!(
        b.pin().await["version"],
        7,
        "the pin is the user's to update"
    );
    let l = b.listed().await;
    assert_eq!(l["pin"]["version"], 7);
    assert_eq!(l["updateAvailable"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn make_again_of_a_look_result_uses_the_cards_look_version() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    let (_, src) = b.with_look("a fox").await;
    b.save_look("pastel,", "soft", true).await;
    let r = b
        .core
        .post(
            "/api/recipes/again",
            json!({"asset": src["id"], "mode": "exact", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let a = b.made(&r.json()["jobs"][0]).await;
    let run = last_run(&b);
    assert_eq!(run["inputs"]["prompt"], "neon city, a fox glowing", "{run}");
    let card = &a["meta"]["recipe"];
    assert_eq!(card["look"], json!({"id": "neon", "version": 1}), "{card}");
    assert_eq!(card["style"], src["meta"]["recipe"]["style"]);
    assert_eq!(card["inputs"]["prompt"], "a fox");
    // Change the prompt: the card's style joins the new one.
    let r = b
        .core
        .post(
            "/api/recipes/again",
            json!({"asset": src["id"], "mode": "change", "inputs": {"prompt": "a hare"}, "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    b.made(&r.json()["jobs"][0]).await;
    assert_eq!(
        last_run(&b)["inputs"]["prompt"],
        "neon city, a hare glowing"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_looks_pictures_are_served_for_the_studio() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    let r = b.core.get("/api/looks/neon/picture/v1-ref-1.png").await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("content-type").as_deref(), Some("image/png"));
    assert_eq!(
        r.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(r.body, PNG);
    for bad in [
        "/api/looks/neon/picture/look.json",
        "/api/looks/neon/picture/v9-ref-1.png",
        "/api/looks/neon/picture/..%2Flook.json",
        "/api/looks/nope/picture/v1-ref-1.png",
    ] {
        let r = b.core.get(bad).await;
        assert_eq!(r.status, 404, "{bad}: {}", r.text());
    }
}

impl Bench {
    /// Changes the newest record of look `neon` on disk.
    fn edit_look(&self, f: impl FnOnce(&mut Value)) {
        let p = self
            .m
            .paths
            .home
            .join("looks")
            .join("neon")
            .join("look.json");
        let mut l: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        f(&mut l);
        std::fs::write(&p, l.to_string()).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_control_map_reference_is_a_control_map_again_in_another_project() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    // The look keeps what the map was, not where it came from.
    let rec: Value = serde_json::from_slice(
        &std::fs::read(b.m.paths.home.join("looks").join("neon").join("look.json")).unwrap(),
    )
    .unwrap();
    let c = &rec["references"][0]["control"];
    assert_eq!(c["kind"], "pose", "{rec}");
    assert_eq!(c["licence"], "apache-2.0");
    assert!(c.get("from").is_none(), "{c}");
    b.new_project("C").await;
    let (_, a) = b.with_look("a dancer").await;
    let run = last_run(&b);
    assert_eq!(run["inputs"]["addons"][1]["controlKind"], "pose", "{run}");
    let guides = &a["meta"]["made"]["guides"];
    assert_eq!(guides[0]["licence"], "apache-2.0", "{a}");
    assert_eq!(guides[0]["kind"], "pose");
    let refs = b.look_refs().await;
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0]["role"], "control", "{}", refs[0]);
    assert_eq!(refs[0]["meta"]["control"]["kind"], "pose");
    assert!(refs[0]["of"].is_null(), "{}", refs[0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_generation_imports_nothing() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    let r = b
        .generate(json!({"look": "neon", "inputs": {"prompt": "x"}, "addons": [{"id": "nope"}], "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(error(&r)["code"], "AddonRefused");
    let r = b
        .generate(
            json!({"look": "neon", "inputs": {"prompt": "x", "aspect": "5:4"}, "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(b.look_refs().await.is_empty(), "nothing imported");
    assert!(b.runs().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn two_first_runs_at_once_import_a_reference_once() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    let body = json!({"look": "neon", "inputs": {"prompt": "x"}, "actor": human()});
    let (r1, r2) = tokio::join!(b.generate(body.clone()), b.generate(body));
    assert_eq!(r1.status, 200, "{}", r1.text());
    assert_eq!(r2.status, 200, "{}", r2.text());
    b.made(&r1.json()).await;
    b.made(&r2.json()).await;
    assert_eq!(b.look_refs().await.len(), 1);
    // One of them pinned; the other left that pin alone.
    assert_eq!(b.pin().await["version"], 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_prompt_keeps_its_own_spacing_inside() {
    let b = bench().await;
    b.save_look(" neon city, ", "glowing ", false).await;
    b.with_look("  a cat\n\non a  mat ").await;
    assert_eq!(
        last_run(&b)["inputs"]["prompt"],
        "neon city, a cat\n\non a  mat glowing"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_default_the_model_no_longer_takes_is_left_out_with_a_note() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    b.edit_look(|l| l["defaults"]["steps"] = json!(30));
    let (resp, a) = b.with_look("x").await;
    assert_eq!(resp["look"]["droppedDefaults"], json!(["steps"]), "{resp}");
    let note = resp["look"]["notes"][0].as_str().unwrap();
    assert!(note.contains("Neon") && note.contains("steps"), "{note}");
    assert!(last_run(&b)["inputs"].get("steps").is_none());
    assert_eq!(a["meta"]["recipe"]["inputs"]["aspect"], "1:1");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_unknown_here_is_not_offered_for_install() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    b.edit_look(|l| l["model"] = json!("made-elsewhere"));
    let r = b
        .generate(json!({"look": "neon", "inputs": {"prompt": "x"}, "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let e = error(&r);
    assert_eq!(e["code"], "ModelNotInstalled", "{e}");
    assert_eq!(e["whyCode"], "modelUnavailable");
    let msg = e["message"].as_str().unwrap();
    assert!(msg.contains("not available on this PC"), "{msg}");
    assert!(!msg.contains("install"), "{msg}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_look_that_was_deleted_is_listed_and_refused_as_deleted() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    b.with_look("x").await;
    let r = b
        .core
        .api("DELETE", "/api/looks/neon", Some(json!({"actor": human()})))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let l = b.listed().await;
    assert_eq!(l["deleted"], true, "{l}");
    assert_eq!(l["pin"]["version"], 1);
    assert_eq!(l["updateAvailable"], false);
    let r = b
        .generate(json!({"look": "neon", "inputs": {"prompt": "x"}, "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "LookDeleted");
    assert_eq!(error(&r)["whyCode"], "lookDeleted");
    let r = b
        .core
        .post("/api/looks/neon/update", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "LookDeleted");
    // Another project, which never used it: not found, not listed.
    b.new_project("D").await;
    let r = b
        .generate(json!({"look": "neon", "inputs": {"prompt": "x"}, "actor": human()}))
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
    let all = b.core.get("/api/looks").await.json();
    assert_eq!(all, json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_list_carries_the_pinned_version_when_it_is_not_the_newest() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    b.with_look("first").await;
    // The newest is the project's pin: no `pinned`.
    assert!(b.listed().await.get("pinned").is_none());
    b.save_look("pastel,", "soft", true).await;
    // Pinned to 1 with 2 there: the entry is version 2, and `pinned` is version 1's record.
    let l = b.listed().await;
    assert_eq!(l["version"], 2);
    assert_eq!(l["style"]["before"], "pastel,");
    assert_eq!(l["pinned"]["version"], 1, "{l}");
    assert_eq!(l["pinned"]["style"]["before"], STYLE_1.0);
    assert_eq!(l["pinned"]["id"], "neon");
    // A pinned version no longer kept: no `pinned` (the newest runs).
    b.ops(json!([{"op": "setLookPin", "look": "neon", "pin": {"version": 7}}]))
        .await;
    assert!(b.listed().await.get("pinned").is_none());
    // After an update, none either.
    b.ops(json!([{"op": "setLookPin", "look": "neon", "pin": {"version": 1}}]))
        .await;
    assert_eq!(b.listed().await["pinned"]["version"], 1);
    let r = b
        .core
        .post("/api/looks/neon/update", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.json().get("pinned").is_none());
    assert!(b.listed().await.get("pinned").is_none());
}

/// Save as look… from a picture made with a look keeps the look's style (the card's `style`): the user's own prompt
/// is all `inputs.prompt` holds, so without it the new look would not make what the user liked.
#[tokio::test(flavor = "multi_thread")]
async fn a_look_saved_from_a_look_result_keeps_its_style() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    let (_, a) = b.with_look("a cat").await;
    assert_eq!(a["meta"]["recipe"]["inputs"]["prompt"], "a cat");
    let r = b
        .core
        .post(
            "/api/looks",
            json!({"from": {"asset": a["id"]}, "name": "Neon cat", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let l = r.json();
    assert_eq!(
        l["style"],
        json!({"before": STYLE_1.0, "after": STYLE_1.1}),
        "{l}"
    );
    // Its pose guide goes with it, to its ControlNet.
    assert_eq!(l["references"][0]["addon"], "openpose", "{l}");
    // And it makes the same prompt.
    let r = b
        .generate(json!({"look": "neon-cat", "inputs": {"prompt": "a dog"}, "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    b.made(&r.json()).await;
    assert_eq!(last_run(&b)["inputs"]["prompt"], "neon city, a dog glowing");
}

/// `familyChanged` in the list compares the pin with the model of the version the project pins (not the newest's),
/// and follows the run's rule.
#[tokio::test(flavor = "multi_thread")]
async fn the_list_judges_the_model_change_by_the_pinned_version() {
    let b = bench().await;
    b.save_look(STYLE_1.0, STYLE_1.1, false).await;
    b.with_look("first").await;
    assert_eq!(b.listed().await["familyChanged"], false);
    // Version 2 is on another model (no family; its revision is its code).
    let r = b
        .core
        .post(
            "/api/looks",
            json!({"name": "Neon", "model": "runner-test", "overwrite": true, "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let l = b.listed().await;
    assert_eq!(l["updateAvailable"], true, "{l}");
    assert_eq!(
        l["familyChanged"], false,
        "the pinned version's model did not change: {l}"
    );
    let (resp, a) = b.with_look("second").await;
    assert!(resp["look"].get("familyChanged").is_none(), "{resp}");
    assert!(a["meta"]["recipe"].get("approximate").is_none(), "{a}");
}

/// `withoutMissing: false` asks nothing: without a look it is as if left out.
#[tokio::test(flavor = "multi_thread")]
async fn without_missing_false_without_a_look_is_as_if_left_out() {
    let b = bench().await;
    let r = b
        .generate(json!({"model": "again-test", "inputs": {"prompt": "x"}, "withoutMissing": false, "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    b.made(&r.json()).await;
}
