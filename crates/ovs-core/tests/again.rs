//! Make again / More like this / Change the prompt (stage 3a, Decision 4): `POST /api/recipes/again` reads an asset's
//! recipe card and runs the normal generation again. `exact` passes the card's inputs, seed, add-ons and guides and
//! forces the card's variant of every part; `more` makes `count` jobs with new seeds, the variants left to the PC;
//! `change` overlays the inputs. Missing pieces are refused by name (VariantMissing, AddonMissing, GuideMissing,
//! ModelNotInstalled, NoRecipe); a result card says where it came from and how close it is. A fake spawner plays the
//! engine and keeps every request it got; no Python or GPU is used.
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
    /// A card as this PC writes it for `model` with `inputs` and the two add-ons (the map guiding the ControlNet):
    /// the family version and versions match, the variants are `transformer q4, text_encoder fp8, vae bf16` (not
    /// what this PC would pick: bf16 everywhere), the seed 4242.
    fn card(&self, model: &str, inputs: Value) -> Value {
        let fam = self.m.family("again-fam").unwrap();
        let mut engine = versions();
        engine["ovs"] = json!(ovs_core::VERSION);
        json!({
            "v": 1, "model": model, "modelName": "Again Test", "family": "again-fam",
            "familyVersion": family_version(&fam, &self.m.engine_src),
            "variants": {"text_encoder": "fp8", "transformer": "q4", "vae": "bf16"},
            "quality": "balanced",
            "addons": [
                {"id": "style", "kind": "lora", "revision": ADDON_REV, "sha256": SHA_WEIGHT, "strength": 0.7},
                {
                    "id": "openpose", "kind": "controlnet", "revision": ADDON_REV, "sha256": SHA_WEIGHT,
                    "strength": 0.9, "image": "map", "start": 0.1, "end": 0.8
                }
            ],
            "inputs": inputs, "seed": 4242, "size": {"width": 1, "height": 1}, "engine": engine,
            "gpu": "NVIDIA Test GPU", "at": 1
        })
    }

    /// Adds the image asset `id` holding `meta`.
    async fn put(&self, id: &str, meta: Value) {
        let r = self
            .core
            .api(
                "POST",
                "/api/ops",
                Some(json!({"actor": human(), "ops": [{"op": "addAsset", "asset": picture(id, meta)}]})),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
    }

    /// Adds the asset `id` with card `card` (and a `made`).
    async fn put_card(&self, id: &str, card: Value) {
        let made = json!({"model": card["model"], "modelName": card["modelName"], "licence": "apache-2.0",
            "addons": [], "guides": [], "status": {"use": "commercial", "credit": false}});
        self.put(id, json!({"made": made, "recipe": card})).await;
    }

    async fn again(&self, body: Value) -> Resp {
        self.core
            .api("POST", "/api/recipes/again", Some(body))
            .await
    }

    /// The jobs a Make-again request started (it must succeed).
    async fn started(&self, body: Value) -> Vec<Value> {
        let r = self.again(body).await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()["jobs"].as_array().unwrap().clone()
    }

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

#[tokio::test(flavor = "multi_thread")]
async fn exact_runs_the_same_inputs_seed_addons_and_variants() {
    let b = bench().await;
    let inputs = json!({"prompt": "a fox", "picture": "ref", "aspect": "1:1"});
    b.put_card("src", b.card("ref-test", inputs.clone())).await;
    // An agent may make again too.
    let jobs = b
        .started(json!({"asset": "src", "mode": "exact", "actor": agent()}))
        .await;
    assert_eq!(jobs.len(), 1, "{jobs:?}");
    assert_eq!(jobs[0]["kind"], "generate");
    assert_eq!(jobs[0]["gpu"], true, "the GPU lane: {}", jobs[0]);
    let a = b.made(&jobs[0]).await;
    let run = &b.runs()[0];
    // The engine got the card's inputs (the picture as its file), the card's seed, its add-ons and the guide map.
    assert_eq!(run["inputs"]["prompt"], "a fox", "{run}");
    assert_eq!(run["inputs"]["aspect"], "1:1");
    assert_eq!(run["inputs"]["seed"], 4242);
    assert_eq!(run["inputs"]["picture"]["asset"], "ref");
    assert!(run["inputs"]["picture"]["path"].is_string());
    let addons = run["inputs"]["addons"].as_array().unwrap();
    assert_eq!(addons.len(), 2, "{run}");
    assert_eq!(addons[0]["id"], "style");
    assert_eq!(addons[0]["strength"], 0.7);
    assert_eq!(addons[1]["id"], "openpose");
    assert_eq!(addons[1]["strength"], 0.9);
    assert_eq!(addons[1]["start"], 0.1);
    assert_eq!(addons[1]["end"], 0.8);
    assert!(
        addons[1]["image"]
            .as_str()
            .is_some_and(|p| p.ends_with("map.png")),
        "{run}"
    );
    // Every part runs the card's variant, not the one this PC would pick.
    assert_eq!(
        picked(run),
        json!({"text_encoder": "fp8", "transformer": "q4", "vae": "bf16"})
    );
    // The result is a generated asset like any: made and its card, which says where it came from.
    assert!(a["meta"]["made"].is_object(), "{a}");
    let card = &a["meta"]["recipe"];
    assert_eq!(
        card["from"],
        json!({"asset": "src", "mode": "exact"}),
        "{card}"
    );
    assert_eq!(card["seed"], 4242);
    let mut with_seed = inputs.clone();
    with_seed["seed"] = json!(4242);
    assert_eq!(card["inputs"], with_seed, "the inputs it ran with: {card}");
    assert_eq!(card["variants"]["transformer"], "q4");
    assert!(card.get("notExact").is_none(), "{card}");
    assert!(
        card.get("approximate").is_none(),
        "same engine, same family: {card}"
    );
    // It was imported as the agent asked, in one undoable step.
    let h = b.core.get("/api/history").await;
    assert!(h.text().contains("Import"), "{}", h.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_variant_not_installed_is_named_unless_not_exact_is_allowed() {
    let b = bench().await;
    install(&b.m, "again-test", &[("transformer", "q4")]);
    b.put_card("src", b.card("again-test", json!({"prompt": "a fox"})))
        .await;
    let r = b
        .again(json!({"asset": "src", "mode": "exact", "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let e = error(&r);
    assert_eq!(e["code"], "VariantMissing", "{e}");
    assert_eq!(e["whyCode"], "variantMissing");
    assert_eq!(e["part"], "transformer");
    assert_eq!(e["variant"], "q4");
    assert_eq!(e["model"], "again-test");
    assert!(b.runs().is_empty(), "nothing ran");

    let jobs = b
        .started(json!({"asset": "src", "mode": "exact", "allowNotExact": true, "actor": human()}))
        .await;
    let a = b.made(&jobs[0]).await;
    let run = &b.runs()[0];
    // The best installed transformer; the other parts still as the card says.
    assert_eq!(
        picked(run),
        json!({"text_encoder": "fp8", "transformer": "bf16", "vae": "bf16"})
    );
    assert_eq!(run["inputs"]["seed"], 4242);
    let card = &a["meta"]["recipe"];
    assert_eq!(card["notExact"], json!({"transformer": "q4"}), "{card}");
    assert_eq!(card["from"]["mode"], "exact");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_engine_or_a_changed_family_is_marked_approximate() {
    let b = bench().await;
    let mut old = b.card("again-test", json!({"prompt": "a fox"}));
    old["engine"]["torch"] = json!("2.6.0+cu126");
    b.put_card("old", old).await;
    let mut changed = b.card("again-test", json!({"prompt": "a fox"}));
    changed["familyVersion"] = json!("000000000000");
    changed["engine"]["torch"] = json!("2.6.0+cu126");
    b.put_card("changed", changed).await;
    // A card from an engine that reported no versions: nothing to compare, nothing said.
    let mut bare = b.card("again-test", json!({"prompt": "a fox"}));
    bare["engine"] = json!({"ovs": "0.0.1"});
    b.put_card("bare", bare).await;

    let jobs = b
        .started(json!({"asset": "old", "mode": "exact", "actor": human()}))
        .await;
    let a = b.made(&jobs[0]).await;
    assert_eq!(a["meta"]["recipe"]["approximate"], "olderEngine", "{a}");
    let jobs = b
        .started(json!({"asset": "changed", "mode": "exact", "actor": human()}))
        .await;
    let a = b.made(&jobs[0]).await;
    assert_eq!(a["meta"]["recipe"]["approximate"], "familyChanged", "{a}");
    let jobs = b
        .started(json!({"asset": "bare", "mode": "exact", "actor": human()}))
        .await;
    let a = b.made(&jobs[0]).await;
    assert!(a["meta"]["recipe"].get("approximate").is_none(), "{a}");
}

/// `generate` with `takes`: ordinary jobs, each with its own seed; a seed given is the first one's.
#[tokio::test(flavor = "multi_thread")]
async fn takes_queue_a_job_each_with_its_own_seed() {
    let b = bench().await;
    let ask = |takes: Value, inputs: Value| json!({"model": "again-test", "inputs": inputs, "takes": takes, "actor": agent()});
    for bad in [json!(0), json!(5), json!("three")] {
        let r = b
            .core
            .api(
                "POST",
                "/api/generate",
                Some(ask(bad.clone(), json!({"prompt": "a fox"}))),
            )
            .await;
        assert_eq!(r.status, 400, "takes {bad}: {}", r.text());
    }
    // A wrong input starts none of them.
    let r = b
        .core
        .api(
            "POST",
            "/api/generate",
            Some(ask(json!(3), json!({"prompt": "a fox", "seed": -1}))),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = b
        .core
        .api(
            "POST",
            "/api/generate",
            Some(ask(json!(3), json!({"prompt": "a fox", "seed": 7}))),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let jobs = r.json()["jobs"].as_array().unwrap().clone();
    assert_eq!(jobs.len(), 3, "{jobs:?}");
    b.fake.gate.add_permits(3);
    for j in &jobs {
        assert_eq!(j["kind"], "generate");
        let j = b.end(j["id"].as_str().unwrap()).await;
        assert_eq!(j["state"], "done", "{j}");
    }
    let runs = b.runs();
    let mut seeds: Vec<i64> = runs
        .iter()
        .map(|r| r["inputs"]["seed"].as_i64().expect("a seed"))
        .collect();
    assert_eq!(seeds[0], 7);
    seeds.sort_unstable();
    seeds.dedup();
    assert_eq!(seeds.len(), 3, "{runs:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn more_queues_count_jobs_with_new_seeds_and_the_pcs_variants() {
    let b = bench().await;
    b.put_card(
        "src",
        b.card("again-test", json!({"prompt": "hold", "aspect": "9:16"})),
    )
    .await;
    for bad in [0, 5] {
        let r = b
            .again(json!({"asset": "src", "mode": "more", "count": bad, "actor": human()}))
            .await;
        assert_eq!(r.status, 400, "count {bad}: {}", r.text());
    }
    // Review Focus 4: four jobs queue in the GPU lane, each cancellable on its own.
    let jobs = b
        .started(json!({"asset": "src", "mode": "more", "count": 4, "actor": agent()}))
        .await;
    assert_eq!(jobs.len(), 4, "{jobs:?}");
    let ids: Vec<String> = jobs
        .iter()
        .map(|j| j["id"].as_str().unwrap().to_string())
        .collect();
    for j in &jobs {
        assert_eq!(j["kind"], "generate");
        assert_eq!(j["gpu"], true, "{j}");
    }
    let r = b
        .core
        .api("POST", &format!("/api/jobs/{}/cancel", ids[3]), None)
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    b.fake.gate.add_permits(3);
    let mut seeds = vec![];
    for id in &ids[..3] {
        let j = b.end(id).await;
        assert_eq!(j["state"], "done", "{j}");
        let a = b.asset(j["result"]["assets"][0].as_str().unwrap()).await;
        assert_eq!(
            a["meta"]["recipe"]["from"],
            json!({"asset": "src", "mode": "more"})
        );
        seeds.push(a["meta"]["recipe"]["seed"].clone());
    }
    assert_eq!(b.end(&ids[3]).await["state"], "cancelled");
    let runs = b.runs();
    assert_eq!(runs.len(), 3, "the cancelled one never ran");
    for run in &runs {
        assert_eq!(
            run["inputs"]["aspect"], "9:16",
            "otherwise as the card: {run}"
        );
        let s = run["inputs"]["seed"].as_i64().expect("a new seed is given");
        assert_ne!(s, 4242, "a new seed");
        assert!((0..=2_147_483_647).contains(&s), "{s}");
        // The variants are this PC's pick, not the card's.
        assert_eq!(
            picked(run),
            json!({"text_encoder": "bf16", "transformer": "bf16", "vae": "bf16"})
        );
    }
    let mut distinct: Vec<String> = runs
        .iter()
        .map(|r| r["inputs"]["seed"].to_string())
        .collect();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), 3, "each its own seed: {seeds:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn change_overlays_the_inputs_with_a_new_seed_unless_given() {
    let b = bench().await;
    b.put_card(
        "src",
        b.card("again-test", json!({"prompt": "a fox", "aspect": "1:1"})),
    )
    .await;
    // Inputs and count belong to their modes.
    let r = b
        .again(
            json!({"asset": "src", "mode": "exact", "inputs": {"prompt": "x"}, "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = b
        .again(json!({"asset": "src", "mode": "change", "count": 2, "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = b
        .again(json!({"asset": "src", "mode": "again", "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());

    let jobs = b
        .started(json!({"asset": "src", "mode": "change", "inputs": {"prompt": "a wolf"}, "actor": human()}))
        .await;
    assert_eq!(jobs.len(), 1);
    let a = b.made(&jobs[0]).await;
    let run = &b.runs()[0];
    assert_eq!(run["inputs"]["prompt"], "a wolf", "{run}");
    assert_eq!(
        run["inputs"]["aspect"], "1:1",
        "the card's other inputs stay"
    );
    assert_ne!(run["inputs"]["seed"], 4242, "a new seed");
    assert_eq!(
        run["inputs"]["addons"].as_array().map(Vec::len),
        Some(2),
        "the card's add-ons: {run}"
    );
    assert_eq!(picked(run)["transformer"], "bf16", "variants not forced");
    let card = &a["meta"]["recipe"];
    assert_eq!(card["inputs"]["prompt"], "a wolf");
    assert_eq!(card["from"], json!({"asset": "src", "mode": "change"}));

    let jobs = b
        .started(json!({"asset": "src", "mode": "change", "inputs": {"prompt": "a cat", "seed": 5}, "actor": human()}))
        .await;
    b.made(&jobs[0]).await;
    assert_eq!(b.runs()[1]["inputs"]["seed"], 5, "the seed given");
    // An input the model does not take is refused, as a generation would.
    let r = b
        .again(json!({"asset": "src", "mode": "change", "inputs": {"colour": "red"}, "actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_pieces_are_refused_by_name() {
    let b = bench().await;
    let inputs = json!({"prompt": "a fox"});
    let mut no_addon = b.card("again-test", inputs.clone());
    no_addon["addons"][0]["id"] = json!("gone-lora");
    b.put_card("noaddon", no_addon).await;
    let mut no_map = b.card("again-test", inputs.clone());
    no_map["addons"][1]["image"] = json!("gone-map");
    b.put_card("nomap", no_map).await;
    // A picture input whose asset is gone is named too.
    let mut no_input = b.card("ref-test", inputs.clone());
    no_input["inputs"] = json!({"prompt": "a fox", "picture": "gone-picture"});
    b.put_card("noinput", no_input).await;
    let r = b
        .again(json!({"asset": "noinput", "mode": "exact", "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let e = error(&r);
    assert_eq!(e["code"], "InputMissing", "{e}");
    assert_eq!(e["whyCode"], "inputMissing");
    assert_eq!(e["input"], "picture");
    assert_eq!(e["asset"], "gone-picture");
    let mut no_model = b.card("again-test", inputs.clone());
    no_model["model"] = json!("ref-test");
    no_model["inputs"] = json!({"prompt": "a fox", "picture": "ref"});
    b.put_card("nomodel", no_model).await;
    std::fs::remove_file(b.m.paths.marker("ref-test")).unwrap();
    b.put("made-only", json!({"made": {"model": "again-test"}}))
        .await;
    b.put("plain", json!({})).await;

    for mode in ["exact", "more", "change"] {
        let ask = |asset: &str| json!({"asset": asset, "mode": mode, "actor": agent()});
        let r = b.again(ask("noaddon")).await;
        assert_eq!(r.status, 409, "{mode}: {}", r.text());
        let e = error(&r);
        assert_eq!(e["code"], "AddonMissing", "{e}");
        assert_eq!(e["whyCode"], "addonMissing");
        assert_eq!(e["addon"], "gone-lora");

        let r = b.again(ask("nomap")).await;
        assert_eq!(r.status, 409, "{mode}: {}", r.text());
        let e = error(&r);
        assert_eq!(e["code"], "GuideMissing", "{e}");
        assert_eq!(e["whyCode"], "guideMissing");
        assert_eq!(e["asset"], "gone-map");
        assert_eq!(e["addon"], "openpose");

        let r = b.again(ask("nomodel")).await;
        assert_eq!(r.status, 409, "{mode}: {}", r.text());
        let e = error(&r);
        assert_eq!(e["code"], "ModelNotInstalled", "{e}");
        assert_eq!(e["whyCode"], "modelNotInstalled");
        assert_eq!(e["model"], "ref-test");

        // Review Focus 3: a card from before 3a, or none, says why; never a crash.
        let r = b.again(ask("made-only")).await;
        assert_eq!(r.status, 409, "{mode}: {}", r.text());
        let e = error(&r);
        assert_eq!(e["code"], "NoRecipe", "{e}");
        assert_eq!(e["whyCode"], "madeBeforeCards");
        let r = b.again(ask("plain")).await;
        assert_eq!(r.status, 409, "{mode}: {}", r.text());
        let e = error(&r);
        assert_eq!(e["code"], "NoRecipe", "{e}");
        assert_eq!(e["whyCode"], "noCard");

        let r = b.again(ask("nothing-here")).await;
        assert_eq!(r.status, 404, "{mode}: {}", r.text());
    }
    // A card this build cannot read (a later format) is NoRecipe too.
    let mut later = b.card("again-test", inputs.clone());
    later["v"] = json!(2);
    b.put_card("later", later).await;
    let r = b
        .again(json!({"asset": "later", "mode": "exact", "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["whyCode"], "cardNewer");
    let mut broken = b.card("again-test", inputs);
    broken["addons"] = json!("not a list");
    b.put_card("broken", broken).await;
    let r = b
        .again(json!({"asset": "broken", "mode": "exact", "actor": human()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["whyCode"], "cardUnreadable");
    assert!(b.runs().is_empty(), "nothing ran");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_addon_or_a_missing_seed_is_marked_approximate() {
    let b = bench().await;
    let base = b.card("again-test", json!({"prompt": "a fox"}));
    // The LoRA reinstalled under its id at another revision; an add-on change says more than an older engine.
    let mut rev = base.clone();
    rev["addons"][0]["revision"] = json!("ffffffffffffffffffffffffffffffffffffffff");
    rev["engine"]["torch"] = json!("2.6.0+cu126");
    b.put_card("rev", rev).await;
    // The ControlNet's weights are other bytes.
    let mut sha = base.clone();
    sha["addons"][1]["sha256"] =
        json!("3333333333333333333333333333333333333333333333333333333333333333");
    b.put_card("sha", sha).await;
    // A changed family says more than a changed add-on.
    let mut both = base.clone();
    both["familyVersion"] = json!("000000000000");
    both["addons"][0]["revision"] = json!("ffffffffffffffffffffffffffffffffffffffff");
    b.put_card("both", both).await;
    // A card without a seed, for a model that takes one: the engine picks a new one, so it cannot be the same.
    let mut seedless = base.clone();
    seedless.as_object_mut().unwrap().remove("seed");
    seedless["engine"]["torch"] = json!("2.6.0+cu126");
    b.put_card("seedless", seedless).await;

    for (asset, want) in [
        ("rev", "addonChanged"),
        ("sha", "addonChanged"),
        ("both", "familyChanged"),
        ("seedless", "noSeed"),
    ] {
        let jobs = b
            .started(json!({"asset": asset, "mode": "exact", "actor": human()}))
            .await;
        let a = b.made(&jobs[0]).await;
        assert_eq!(a["meta"]["recipe"]["approximate"], want, "{asset}: {a}");
    }
    let last = b.runs().pop().unwrap();
    assert!(
        last["inputs"].get("seed").is_none(),
        "no seed to give: {last}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn change_with_a_null_seed_picks_a_new_one() {
    let b = bench().await;
    b.put_card(
        "src",
        b.card("again-test", json!({"prompt": "a fox", "seed": 4242})),
    )
    .await;
    let jobs = b
        .started(json!({"asset": "src", "mode": "change", "inputs": {"prompt": "a wolf", "seed": null}, "actor": human()}))
        .await;
    b.made(&jobs[0]).await;
    let run = &b.runs()[0];
    let s = run["inputs"]["seed"].as_i64().expect("a new seed is given");
    assert_ne!(s, 4242, "{run}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forced_variant_removed_before_the_run_fails_the_job_by_name() {
    let b = bench().await;
    b.put_card("busy", b.card("again-test", json!({"prompt": "hold"})))
        .await;
    b.put_card("src", b.card("again-test", json!({"prompt": "a fox"})))
        .await;
    // A first job holds the GPU lane; the exact one waits behind it, planned with q4 installed.
    let first = b
        .started(json!({"asset": "busy", "mode": "more", "actor": human()}))
        .await;
    let second = b
        .started(json!({"asset": "src", "mode": "exact", "actor": human()}))
        .await;
    for _ in 0..1500 {
        if !b.runs().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(b.runs().len(), 1, "the first job is in the engine");
    install(&b.m, "again-test", &[("transformer", "q4")]);
    b.fake.gate.add_permits(1);
    let j = b.end(second[0]["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "failed", "{j}");
    let why = j["error"].as_str().unwrap_or_default();
    assert!(
        why.contains("transformer") && why.contains("q4") && why.contains("not installed"),
        "{j}"
    );
    assert_eq!(
        b.end(first[0]["id"].as_str().unwrap()).await["state"],
        "done"
    );
    assert_eq!(b.runs().len(), 1, "the exact run never reached the engine");
}

#[tokio::test(flavor = "multi_thread")]
async fn exact_runs_a_runner_model_with_the_cards_seed() {
    let b = bench().await;
    let mut engine = versions();
    engine["ovs"] = json!(ovs_core::VERSION);
    let card = json!({
        "v": 1, "model": "runner-test", "modelName": "Runner", "familyVersion": RUNNER_REV, "quality": "balanced",
        "addons": [], "inputs": {"prompt": "a fox"}, "seed": 77, "engine": engine, "at": 1
    });
    b.put_card("src", card).await;
    let jobs = b
        .started(json!({"asset": "src", "mode": "exact", "actor": agent()}))
        .await;
    let a = b.made(&jobs[0]).await;
    let got: Vec<Value> = b
        .fake
        .got
        .lock()
        .unwrap()
        .iter()
        .filter(|v| v["op"] == "generate")
        .cloned()
        .collect();
    assert_eq!(got.len(), 1, "one runner process");
    assert_eq!(got[0]["inputs"], json!({"prompt": "a fox", "seed": 77}));
    assert!(b.runs().is_empty(), "no family engine run");
    let c = &a["meta"]["recipe"];
    assert_eq!(c["from"], json!({"asset": "src", "mode": "exact"}), "{c}");
    assert_eq!(c["seed"], 77);
    assert_eq!(c["familyVersion"], RUNNER_REV);
    assert!(c.get("variants").is_none(), "{c}");
    assert!(c.get("approximate").is_none(), "{c}");
}

/// Stage 3a review: `make_again` is a chain step. Its job answer is waited on (exact), and a following step reads the
/// asset it made (`result.assets.0` of the step's output) and puts it on the timeline.
#[tokio::test(flavor = "multi_thread")]
async fn make_again_is_a_chain_step_whose_result_the_next_step_reads() {
    let b = bench().await;
    b.put_card(
        "src",
        b.card(
            "ref-test",
            json!({"prompt": "a fox", "picture": "ref", "aspect": "1:1"}),
        ),
    )
    .await;
    let p = b.core.get("/api/project").await.json();
    let seq = p["project"]["mainSequence"].as_str().unwrap().to_string();
    let r = b
        .core
        .post(
            "/api/chains",
            json!({"label": "again", "actor": agent(), "side": "external", "steps": [
                {"id": "m", "tool": "make_again", "args": {"asset": "src", "mode": "exact"}},
                {"tool": "add_clip", "args": {
                    "asset": {"$from": "m", "path": "assets.0"}, "track": "V1", "startSec": 0, "outSec": 2}},
            ]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = b.end(r.json()["job"]["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    let steps = j["result"]["steps"].as_array().unwrap();
    assert_eq!(steps[0]["state"], "done", "{j}");
    assert!(
        steps[0]["jobId"].is_string(),
        "the step waited on its job: {j}"
    );
    let made = steps[0]["output"]["assets"][0]
        .as_str()
        .unwrap()
        .to_string();
    let a = b.asset(&made).await;
    assert_eq!(a["meta"]["recipe"]["from"]["asset"], "src", "{a}");
    let s = b.core.get(&format!("/api/sequence/{seq}")).await.json();
    let on_timeline = s["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| t["items"].as_array().unwrap().clone())
        .any(|i| i["asset"] == made.as_str());
    assert!(on_timeline, "the next step used the result: {s}");
}

/// 3a fix wave: `GET /api/models/{id}/runs` says which variant of each part a run takes on this PC and what the user
/// installed: FP8 chosen in the library, bf16 (made from the same files) runs because it fits the 32 GB card.
#[tokio::test(flavor = "multi_thread")]
async fn runs_says_which_variant_runs_and_which_one_was_installed() {
    let b = bench().await;
    std::fs::write(
        b.m.paths.marker("again-test"),
        json!({"id": "again-test", "packages": [], "files": [], "at": 1,
            "variants": {"text_encoder": ["bf16"], "transformer": ["fp8"], "vae": ["bf16"]}})
        .to_string(),
    )
    .unwrap();
    let r = b.core.api("GET", "/api/models/again-test/runs", None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let v = r.json();
    assert_eq!(v["runs"]["transformer"], "bf16", "{v}");
    assert_eq!(v["chosen"]["transformer"], json!(["fp8"]), "{v}");
    assert_eq!(v["differs"], json!({"transformer": "bf16"}), "{v}");
    assert_eq!(v["slow"], false, "{v}");
    // Installed as it runs: nothing differs.
    install(&b.m, "again-test", &[]);
    let v = b
        .core
        .api("GET", "/api/models/again-test/runs", None)
        .await
        .json();
    assert_eq!(v["differs"], json!({}), "{v}");
    // A model without a family (a runner) has no parts to pick: runs is null.
    let v = b
        .core
        .api("GET", "/api/models/runner-test/runs", None)
        .await
        .json();
    assert!(v["runs"].is_null(), "{v}");
    // An unknown model.
    assert_eq!(
        b.core
            .api("GET", "/api/models/nope/runs", None)
            .await
            .status,
        404
    );
}
