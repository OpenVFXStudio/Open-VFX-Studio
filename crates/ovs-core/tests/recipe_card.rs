//! The recipe card (stage 3a, Decisions 1 to 3): every generated asset keeps `meta.recipe` beside `meta.made`, read
//! from what the engine reports it ran (the variant of each part, the seed, its package versions) and what the request
//! asked for (inputs with assets by id, add-ons by id with revision and sha256). A card never holds a token, a home
//! path or an absolute file path (Review Focus 2). A fake spawner plays the engine; no Python or GPU is used.
use crate::common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use ovs_core::models::Models;
use ovs_core::models::recipe_card::{RecipeCard, family_version};
use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;

/// A 1×1 PNG, what the fake engine "generates" and what the project's reference picture is.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

const BASE: &str = "acme/base-model";
const SHA_WEIGHT: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const SHA_OTHER: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const ADDON_REV: &str = "f332072aa78be7aecdf3ee76d5c247082da564a6";
const RUNNER_REV: &str = "0123456789abcdef0123456789abcdef01234567";
/// What a leaky engine might put in a result: a token and a path in the user's home. Neither may reach a card.
const TOKEN: &str = "hf_SecretTokenThatMustNeverBeKept";

/// The versions the fake engine reports, plus keys a card must not take.
fn engine_report() -> Value {
    json!({
        "python": "3.12.4", "torch": "2.7.0+cu128", "diffusers": "0.36.0", "transformers": "5.0.0", "cuda": "12.8",
        "executable": "C:\\Users\\someone\\.ovs\\python\\python.exe", "token": TOKEN
    })
}

/// Plays the engine (family runs) and the per-job runner (`generate`); every engine request is kept.
struct Fake {
    got: Arc<Mutex<Vec<Value>>>,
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

/// The result of a family run: the prompt `two` makes two pictures; `old engine` answers as an engine from before
/// 3a (no variants, no versions); else one picture, the variants picked, the versions.
fn family_result(req: &Value) -> Value {
    let dir = PathBuf::from(req["out"].as_str().unwrap());
    let prompt = req["inputs"]["prompt"].as_str().unwrap_or_default();
    std::fs::write(dir.join("image.png"), PNG).unwrap();
    let mut files = vec![json!("image.png")];
    if prompt == "two" {
        std::fs::write(dir.join("image-2.png"), PNG).unwrap();
        // An adapter may name a file by its absolute path inside its folder.
        files.push(json!(dir.join("image-2.png").to_string_lossy()));
    }
    if prompt == "old engine" {
        return json!({"kind": "image", "files": files, "seed": 7});
    }
    let variants: serde_json::Map<String, Value> = req["pick"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(part, c)| (part.clone(), c["variant"].clone()))
        .collect();
    json!({
        "kind": "image", "files": files, "seed": 1_234_567, "variants": variants, "engine": engine_report(),
        "token": TOKEN, "out": dir.to_string_lossy()
    })
}

async fn play_engine(
    stdin: tokio::io::DuplexStream,
    mut out: tokio::io::DuplexStream,
    done: tokio::sync::oneshot::Sender<i32>,
    kill: CancellationToken,
    got: Arc<Mutex<Vec<Value>>>,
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
        let id = req["id"].clone();
        match req["op"].as_str().unwrap_or_default() {
            "run" => say(&mut out, json!({"id": id, "result": family_result(&req)})).await,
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
            tokio::spawn(play_engine(in_r, out_w, tx, kill.clone(), self.got.clone()));
        } else if is_runner {
            tokio::spawn(async move {
                let mut stdin = String::new();
                let _ = in_r.read_to_string(&mut stdin).await;
                let job: Value = serde_json::from_str(&stdin).unwrap();
                let dir = PathBuf::from(job["out"].as_str().unwrap());
                std::fs::write(dir.join("image.png"), PNG).unwrap();
                let result = json!({"kind": "image", "files": ["image.png"], "seed": 99, "engine": engine_report()});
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

/// `card-test` (a family that takes every kind of add-on), `ref-test` (the same family with a picture input) and
/// `runner-test` (a runner model, no family), in a folder named with a space and Korean.
fn model_root() -> Tmp {
    let root = Tmp::new("ovs-card 레시피-");
    let z = include_str!("../../../recipes/z-image-turbo/recipe.json");
    let zf = include_str!("../../../families/z-image-turbo/family.json");
    let fd = root.path().join("families").join("card-test");
    std::fs::create_dir_all(&fd).unwrap();
    let mut f: Value = serde_json::from_str(zf).unwrap();
    f["id"] = json!("card-test");
    f["addons"] = json!({"base": [BASE], "lora": true, "controlnet": true, "ipadapter": true});
    f["pipeline"] = json!("diffusers:StableDiffusionXLPipeline");
    std::fs::write(fd.join("family.json"), f.to_string()).unwrap();
    std::fs::write(fd.join("family.py"), "# the card test family\n").unwrap();
    for (id, name, extra_input) in [
        ("card-test", "Card Test", None),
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
        r["family"] = json!("card-test");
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
            "inputs": [{"id": "prompt", "type": "text", "label": "Prompt", "required": true}]
        })
        .to_string(),
    )
    .unwrap();
    root
}

fn install(m: &Models, id: &str) {
    let marker = m.paths.marker(id);
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    let variants = json!({"text_encoder": ["bf16", "fp8"], "transformer": ["bf16", "fp8", "q8", "q6", "q4"], "vae": ["bf16"]});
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

/// An installed add-on record: its weight file and another file, each with its sha256.
fn put_addon(m: &Models, id: &str, kind: &str, extra: Value) {
    let mut v = json!({
        "id": id, "name": format!("Name of {id}"), "kind": kind, "base": [BASE], "source": "huggingface",
        "repo": "org/name", "revision": ADDON_REV,
        "files": [
            {"path": "config.json", "sha256": SHA_OTHER, "bytes": 10},
            {"path": "a.safetensors", "sha256": SHA_WEIGHT, "bytes": 1000}
        ],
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
    got: Arc<Mutex<Vec<Value>>>,
    proj: PathBuf,
    _root: Tmp,
}

/// The models installed, a project (in a folder named with a space and Korean) holding the picture `ref` and the pose
/// map `map` made from it.
async fn bench() -> Bench {
    let root = model_root();
    let home = Tmp::new("ovs-home 홈-");
    let got = Arc::new(Mutex::new(Vec::new()));
    let m = Arc::new(crate::common::models(
        root.path().join("recipes"),
        PathBuf::from("engine"),
        home.path().to_path_buf(),
        Arc::new(Fake { got: got.clone() }),
        Arc::new(NoFetch),
        Some(system().gpu),
    ));
    m.set_system_for_tests(Some(system()));
    for id in ["card-test", "ref-test", "runner-test"] {
        install(&m, id);
    }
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
    let picture = |id: &str, meta: Value, role: Option<&str>| {
        let mut a = json!({
            "id": id, "path": format!("media/{id}.png"), "kind": "image", "durationFrames": 1, "srcFps": 30,
            "width": 1, "height": 1, "hasAudio": false, "vfr": false, "proxy": null, "meta": meta
        });
        if let Some(role) = role {
            a["role"] = json!(role);
            a["of"] = json!("ref");
        }
        a
    };
    let control = json!({"control": {
        "kind": "pose", "settings": {}, "from": {"asset": "ref"}, "detector": "dwpose",
        "licence": "apache-2.0", "label": {"use": "commercial", "credit": false}
    }});
    let r = core
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": [
                {"op": "addAsset", "asset": picture("ref", json!({}), None)},
                {"op": "addAsset", "asset": picture("map", control, Some("control"))}
            ]})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    Bench {
        core,
        m,
        got,
        proj,
        _root: root,
    }
}

impl Bench {
    /// The job's end, for a generation that must succeed.
    async fn done(&self, body: Value) -> Value {
        let mut body = body;
        body["actor"] = agent();
        let r = self.core.api("POST", "/api/generate", Some(body)).await;
        assert_eq!(r.status, 200, "{}", r.text());
        let id = r.json()["id"].as_str().unwrap().to_string();
        for _ in 0..1500 {
            let j = self
                .core
                .api("GET", &format!("/api/jobs/{id}"), None)
                .await
                .json();
            if ["done", "failed", "cancelled"].contains(&j["state"].as_str().unwrap_or("")) {
                assert_eq!(j["state"], "done", "{j}");
                return j;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("job {id} did not end");
    }

    async fn asset(&self, id: &str) -> Value {
        let p = self.core.get("/api/project").await.json();
        p["project"]["assets"][id].clone()
    }

    /// The cards of the job's assets, in order.
    async fn cards(&self, job: &Value) -> Vec<Value> {
        let mut out = vec![];
        for aid in job["result"]["assets"].as_array().unwrap() {
            let a = self.asset(aid.as_str().unwrap()).await;
            assert!(
                a["meta"]["made"].is_object(),
                "made stays beside the card: {a}"
            );
            out.push(a["meta"]["recipe"].clone());
        }
        out
    }

    fn runs(&self) -> Vec<Value> {
        self.got
            .lock()
            .unwrap()
            .iter()
            .filter(|v| v["op"] == "run")
            .cloned()
            .collect()
    }

    /// Review Focus 2: no token, no home or project path, no absolute path anywhere in `card`.
    fn assert_clean(&self, card: &Value) {
        let home = self.m.paths.home.to_string_lossy().to_string();
        let proj = self.proj.to_string_lossy().to_string();
        let mut strings = vec![];
        walk(card, &mut strings);
        for s in strings {
            assert!(
                !s.contains(TOKEN) && !s.starts_with("hf_"),
                "a token in the card: {s}"
            );
            assert!(!s.contains(&home), "the home path in the card: {s}");
            assert!(!s.contains(&proj), "the project path in the card: {s}");
            assert!(
                !Path::new(&s).is_absolute() && !s.contains(":\\") && !s.starts_with('/'),
                "an absolute path in the card: {s}"
            );
            assert!(!s.contains("Users"), "a user folder in the card: {s}");
        }
    }
}

/// Every key and string value in `v`.
fn walk(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
        Value::Object(o) => o.iter().for_each(|(k, x)| {
            out.push(k.clone());
            walk(x, out)
        }),
        _ => {}
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_family_run_leaves_a_full_card() {
    let b = bench().await;
    put_addon(&b.m, "style", "lora", json!({}));
    put_addon(
        &b.m,
        "openpose",
        "controlnet",
        json!({"class": "ControlNetModel", "weight": null}),
    );
    let job = b
        .done(json!({
            "model": "ref-test",
            "inputs": {"prompt": "a fox", "picture": "ref", "aspect": "1:1"},
            // A mode on a LoRA or a ControlNet that is not a union is ignored by the run, so the card keeps none.
            "addons": [
                {"id": "style", "strength": 0.7, "mode": "any text at all"},
                {"id": "openpose", "image": "map", "strength": 0.9, "start": 0.1, "end": 0.8, "mode": "pose"}
            ]
        }))
        .await;
    let cards = b.cards(&job).await;
    assert_eq!(cards.len(), 1);
    let card = &cards[0];
    assert_eq!(card["v"], 1, "{card}");
    assert_eq!(card["model"], "ref-test");
    assert_eq!(card["modelName"], "Ref Test");
    assert_eq!(card["family"], "card-test");
    let fam = b.m.family("card-test").unwrap();
    assert_eq!(
        card["familyVersion"],
        json!(family_version(&fam, &b.m.engine_src))
    );
    // The variants are what the engine says it loaded: the pick it was sent.
    let pick = &b.runs()[0]["pick"];
    let parts = card["variants"].as_object().unwrap();
    assert_eq!(parts.len(), 3, "{card}");
    for (part, v) in parts {
        assert_eq!(*v, pick[part]["variant"], "{part}: {card}");
    }
    assert_eq!(card["quality"], "balanced");
    // Every recipe input, the picture by its id (the engine got its path), defaults filled.
    assert_eq!(
        card["inputs"],
        json!({"prompt": "a fox", "picture": "ref", "aspect": "1:1"}),
        "{card}"
    );
    assert!(b.runs()[0]["inputs"]["picture"]["path"].is_string());
    assert_eq!(card["seed"], 1_234_567);
    assert_eq!(card["size"], json!({"width": 1, "height": 1}), "{card}");
    assert_eq!(
        card["engine"],
        json!({
            "ovs": ovs_core::VERSION, "python": "3.12.4", "torch": "2.7.0+cu128", "diffusers": "0.36.0",
            "transformers": "5.0.0", "cuda": "12.8"
        }),
        "only the versions: {card}"
    );
    assert_eq!(card["gpu"], "NVIDIA Test GPU");
    assert!(card["at"].as_i64().is_some_and(|t| t > 0), "{card}");
    assert!(card.get("index").is_none(), "one picture, no index: {card}");
    // Add-ons by id with their revision and the sha256 of their weight; the guide map by its asset id.
    assert_eq!(
        card["addons"],
        json!([
            {"id": "style", "kind": "lora", "revision": ADDON_REV, "sha256": SHA_WEIGHT, "strength": 0.7},
            {
                "id": "openpose", "kind": "controlnet", "revision": ADDON_REV, "sha256": SHA_WEIGHT, "strength": 0.9,
                "image": "map", "start": 0.1, "end": 0.8
            }
        ]),
        "{card}"
    );
    b.assert_clean(card);
    // It reads back as the card.
    let read: RecipeCard = serde_json::from_value(card.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), *card);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_typed_seed_and_defaults_are_kept() {
    let b = bench().await;
    put_addon(
        &b.m,
        "union",
        "controlnet",
        json!({"class": "ControlNetUnionModel", "modes": ["canny", "pose"], "weight": null, "files": [
            {"path": "config.json", "sha256": SHA_OTHER, "bytes": 10},
            {"path": "diffusion_pytorch_model.safetensors", "sha256": SHA_WEIGHT, "bytes": 5000}
        ]}),
    );
    let job = b
        .done(json!({
            "model": "card-test",
            "inputs": {"prompt": "a fox", "seed": 42},
            "addons": [{"id": "union", "image": "map", "mode": "pose"}]
        }))
        .await;
    let card = &b.cards(&job).await[0];
    // The default aspect is an input of the card too; the typed seed is in the inputs.
    assert_eq!(
        card["inputs"],
        json!({"prompt": "a fox", "aspect": "16:9", "seed": 42}),
        "{card}"
    );
    // A ControlNet without a named weight: the sha256 of its largest file; the default strength and the whole run.
    assert_eq!(
        card["addons"][0],
        json!({
            "id": "union", "kind": "controlnet", "revision": ADDON_REV, "sha256": SHA_WEIGHT, "strength": 0.8,
            "image": "map", "mode": "pose", "start": 0.0, "end": 1.0
        }),
        "{card}"
    );
    b.assert_clean(card);
}

#[tokio::test(flavor = "multi_thread")]
async fn each_picture_of_a_run_gets_the_card_with_its_index() {
    let b = bench().await;
    let job = b
        .done(json!({"model": "card-test", "inputs": {"prompt": "two"}}))
        .await;
    let cards = b.cards(&job).await;
    assert_eq!(cards.len(), 2, "{job}");
    assert_eq!(cards[0]["index"], 0, "{}", cards[0]);
    assert_eq!(cards[1]["index"], 1, "{}", cards[1]);
    let strip = |c: &Value| {
        let mut c = c.clone();
        c.as_object_mut().unwrap().remove("index");
        c
    };
    assert_eq!(
        strip(&cards[0]),
        strip(&cards[1]),
        "the same card otherwise"
    );
    for c in &cards {
        b.assert_clean(c);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_from_before_cards_leaves_what_it_said() {
    let b = bench().await;
    let job = b
        .done(json!({"model": "card-test", "inputs": {"prompt": "old engine"}}))
        .await;
    let card = &b.cards(&job).await[0];
    assert_eq!(card["v"], 1);
    assert_eq!(card["seed"], 7, "{card}");
    assert!(card.get("variants").is_none(), "{card}");
    assert_eq!(card["engine"], json!({"ovs": ovs_core::VERSION}), "{card}");
    b.assert_clean(card);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_runner_model_card_uses_its_revision() {
    let b = bench().await;
    let job = b
        .done(json!({"model": "runner-test", "inputs": {"prompt": "a fox"}}))
        .await;
    let card = &b.cards(&job).await[0];
    assert_eq!(card["model"], "runner-test", "{card}");
    assert!(card.get("family").is_none(), "{card}");
    assert_eq!(card["familyVersion"], RUNNER_REV, "{card}");
    assert!(card.get("variants").is_none(), "{card}");
    assert_eq!(card["seed"], 99);
    assert_eq!(card["engine"]["torch"], "2.7.0+cu128", "{card}");
    assert_eq!(card["addons"], json!([]));
    b.assert_clean(card);
}

/// A family folder with `family.json` and `family.py`.
fn family_dir(root: &Path, id: &str, generated: bool) -> ovs_core::models::family::Family {
    let dir = root.join("families").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let mut f: Value =
        serde_json::from_str(include_str!("../../../families/z-image-turbo/family.json")).unwrap();
    f["id"] = json!(id);
    if generated {
        f["generated"] = json!(true);
        f["pipeline"] = json!("diffusers:StableDiffusionXLPipeline");
    }
    std::fs::write(dir.join("family.json"), f.to_string()).unwrap();
    std::fs::write(
        dir.join("family.py"),
        "from ovs_engine import generic\nbuild, run = generic.family(\"diffusers:X\", \"image\")\n",
    )
    .unwrap();
    ovs_core::models::family::load_families(&root.join("families"))
        .0
        .remove(id)
        .unwrap()
}

#[test]
fn family_version_changes_with_its_code_only() {
    let root = Tmp::new("ovs-famver 버전-");
    let engine = root.path().join("engine");
    std::fs::create_dir_all(engine.join("ovs_engine")).unwrap();
    std::fs::write(engine.join("ovs_engine").join("generic.py"), "# v1\n").unwrap();
    let f = family_dir(root.path(), "fam", false);
    let v1 = family_version(&f, &engine);
    assert_eq!(v1.len(), 12, "{v1}");
    assert!(
        v1.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "{v1}"
    );
    assert_eq!(
        family_version(&f, &engine),
        v1,
        "stable while nothing changes"
    );
    std::fs::write(f.dir.join("family.py"), "# changed\n").unwrap();
    let v2 = family_version(&f, &engine);
    assert_ne!(v2, v1, "family.py changed");
    let mut json: Value =
        serde_json::from_slice(&std::fs::read(f.dir.join("family.json")).unwrap()).unwrap();
    json["name"] = json!("Renamed");
    std::fs::write(f.dir.join("family.json"), json.to_string()).unwrap();
    assert_ne!(family_version(&f, &engine), v2, "family.json changed");

    // A generated family runs the engine's generic module: its source is part of the version.
    let g = family_dir(root.path(), "gen", true);
    let g1 = family_version(&g, &engine);
    assert_eq!(family_version(&g, &engine), g1);
    std::fs::write(engine.join("ovs_engine").join("generic.py"), "# v2\n").unwrap();
    assert_ne!(
        family_version(&g, &engine),
        g1,
        "the generic module changed"
    );
}
