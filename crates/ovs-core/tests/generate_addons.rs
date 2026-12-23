//! Generating with add-ons (stage 2c, Decisions 13 to 15): what a request may ask for (each refusal has its code),
//! what the engine is told (resolved paths and defaults), that the add-ons' bytes count in the GPU memory a run
//! plans, and that a generated asset keeps what made it. A fake spawner plays the engine; no Python or GPU is used.
use crate::common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use ovs_core::models::Models;
use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;

/// A 1×1 PNG, what the fake engine "generates" and what the project's reference picture is.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

/// Z-Image Turbo's repository (the shipped family takes LoRAs made for it) and the test family's own.
const Z_BASE: &str = "Tongyi-MAI/Z-Image-Turbo";
const CTL_BASE: &str = "acme/base-model";
const SHA: &str = "abcdefabcdefabcdefabcdefabcdefabcdefabcdefabcdefabcdefabcdefabcd";

/// Plays the engine; every request line it gets is kept. `uv pip` answers too (what installing peft takes), each
/// call kept in `pips`.
struct Fake {
    got: Arc<Mutex<Vec<Value>>>,
    pips: Arc<Mutex<Vec<Vec<String>>>>,
}

/// What `uv pip freeze` of the engine environment says.
const FREEZE: &str = "diffusers==0.43.0
huggingface-hub==1.2.0
torch==2.7.0+cu128
transformers==5.0.0
";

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
            "run" => {
                let dir = PathBuf::from(req["out"].as_str().unwrap());
                std::fs::write(dir.join("image.png"), PNG).unwrap();
                say(
                    &mut out,
                    json!({"id": id, "result": {"kind": "image", "files": ["image.png"], "seed": 7}}),
                )
                .await;
            }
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
        let is_engine = spec.args.last().is_some_and(|a| a == "engine");
        let args: Vec<String> = spec
            .args
            .iter()
            .map(|a| a.to_string_lossy().to_string())
            .collect();
        let args = with_requirements(args);
        let (mut out_w, out_r) = tokio::io::duplex(1 << 16);
        let (_err_w, err_r) = tokio::io::duplex(1 << 16);
        let (in_w, in_r) = tokio::io::duplex(1 << 16);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let kill = CancellationToken::new();
        if is_engine {
            tokio::spawn(play_engine(in_r, out_w, tx, kill.clone(), self.got.clone()));
        } else if args.first().map(String::as_str) == Some("pip") {
            self.pips.lock().unwrap().push(args.clone());
            let freeze = args.get(1).map(String::as_str) == Some("freeze");
            tokio::spawn(async move {
                if freeze {
                    let _ = out_w.write_all(FREEZE.as_bytes()).await;
                }
                drop(out_w);
                let _ = tx.send(0);
            });
        } else {
            // nvidia-smi and anything else: not here (the card alone is the budget).
            let _ = tx.send(1);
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

fn system(vram: f64) -> ovs_core::models::sysinfo::SystemInfo {
    ovs_core::models::sysinfo::SystemInfo {
        os: crate::common::nvidia_pc().os.to_string(),
        gpu: ovs_core::models::gpu::Gpu {
            vendor: "nvidia".into(),
            name: "NVIDIA Test GPU".into(),
            vram_gb: vram,
        },
        ram_gb: 64.0,
        free_disk_gb: 300.0,
    }
}

/// The shipped Z-Image Turbo, and `ctl-test`: the same with a family that takes every kind of add-on.
fn family_root() -> Tmp {
    let root = Tmp::new("ovs-gen-addons-");
    let z = include_str!("../../../recipes/z-image-turbo/recipe.json");
    let zf = include_str!("../../../families/z-image-turbo/family.json");
    for (id, recipe, family) in [
        ("z-image-turbo", z.to_string(), zf.to_string()),
        (
            "ctl-test",
            {
                let mut r: Value = serde_json::from_str(z).unwrap();
                r["id"] = json!("ctl-test");
                r["name"] = json!("Control Test");
                r["family"] = json!("ctl-test");
                r["repo"] = json!(CTL_BASE);
                r["licenseName"] = json!("Apache License 2.0");
                r.to_string()
            },
            {
                let mut f: Value = serde_json::from_str(zf).unwrap();
                f["id"] = json!("ctl-test");
                f["addons"] = json!({"base": [CTL_BASE], "lora": true, "controlnet": true, "ipadapter": true});
                // A pipeline OVS knows: which ControlNets pair with it is checked before a run.
                f["pipeline"] = json!("diffusers:StableDiffusionXLPipeline");
                f.to_string()
            },
        ),
        (
            "agent-fam",
            {
                let mut r: Value = serde_json::from_str(z).unwrap();
                r["id"] = json!("agent-fam");
                r["name"] = json!("Agent Family");
                r["family"] = json!("agent-fam");
                r["source"] = json!("agent");
                r["repo"] = json!(CTL_BASE);
                r.to_string()
            },
            {
                // Its family.json claims every kind: an agent-made family's own code still takes none.
                let mut f: Value = serde_json::from_str(zf).unwrap();
                f["id"] = json!("agent-fam");
                f["addons"] = json!({"base": [CTL_BASE], "lora": true, "controlnet": true, "ipadapter": true});
                f["pipeline"] = json!("diffusers:StableDiffusionXLPipeline");
                f.to_string()
            },
        ),
    ] {
        let rd = root.path().join("recipes").join(id);
        let fd = root.path().join("families").join(id);
        std::fs::create_dir_all(&rd).unwrap();
        std::fs::create_dir_all(&fd).unwrap();
        std::fs::write(rd.join("recipe.json"), recipe).unwrap();
        std::fs::write(fd.join("family.json"), family).unwrap();
    }
    let rd = root.path().join("recipes").join("runner-test");
    std::fs::create_dir_all(&rd).unwrap();
    std::fs::write(
        rd.join("recipe.json"),
        json!({
            "id": "runner-test", "name": "Runner", "kind": "image", "output": "image", "python": {"packages": []}, "capabilities": ["text-to-image"], "summary": "x",
            "license": "mit", "commercial": true, "reviewed": true, "vramGb": 1, "diskGb": 1, "runner": "diffusers",
            "repo": Z_BASE, "inputs": [{"id": "prompt", "type": "text", "label": "Prompt", "required": true}]
        })
        .to_string(),
    )
    .unwrap();
    root
}

const PACKAGES: [&str; 6] = [
    "diffusers>=0.43",
    "transformers>=5",
    "accelerate>=1.16",
    "sentencepiece",
    "pillow",
    "gguf",
];

fn install(m: &Models, id: &str) {
    let marker = m.paths.marker(id);
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    let variants = json!({"text_encoder": ["bf16", "fp8"], "transformer": ["bf16", "fp8", "q8", "q6", "q4"], "vae": ["bf16"]});
    std::fs::write(
        &marker,
        json!({"id": id, "packages": PACKAGES, "files": [], "variants": variants, "at": 1})
            .to_string(),
    )
    .unwrap();
    let py = m.paths.python();
    std::fs::create_dir_all(py.parent().unwrap()).unwrap();
    std::fs::write(&py, "").unwrap();
}

/// An installed add-on record.
fn put_addon(m: &Models, id: &str, kind: &str, base: &str, extra: Value) {
    let mut v = json!({
        "id": id, "name": format!("Name of {id}"), "kind": kind, "base": [base], "source": "huggingface",
        "repo": "org/name", "revision": "f332072aa78be7aecdf3ee76d5c247082da564a6",
        "files": [{"path": "a.safetensors", "sha256": SHA, "bytes": 1000}],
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
    pips: Arc<Mutex<Vec<Vec<String>>>>,
    proj: PathBuf,
}

/// Both families installed, a project with the video asset `av` and the picture `ref`; the card has `card_gb`.
async fn bench(card_gb: f64) -> Bench {
    let root = family_root();
    let home = Tmp::new("ovs-home-");
    let got = Arc::new(Mutex::new(Vec::new()));
    let pips = Arc::new(Mutex::new(Vec::new()));
    let m = Arc::new(crate::common::models(
        root.path().join("recipes"),
        PathBuf::from("engine"),
        home.path().to_path_buf(),
        Arc::new(Fake {
            got: got.clone(),
            pips: pips.clone(),
        }),
        Arc::new(NoFetch),
        Some(system(card_gb).gpu),
    ));
    m.set_system_for_tests(Some(system(card_gb)));
    install(&m, "z-image-turbo");
    install(&m, "ctl-test");
    install(&m, "runner-test");
    install(&m, "agent-fam");
    // Every family here has peft already, unless a test says otherwise (as a family installed before 2c).
    for id in ["z-image-turbo", "ctl-test", "agent-fam"] {
        with_peft(&m, id, true);
    }
    let uv = m.paths.uv();
    std::fs::create_dir_all(uv.parent().unwrap()).unwrap();
    std::fs::write(&uv, "").unwrap();
    // The folder of recipes and families lives as long as the test.
    std::mem::forget(root);
    let core = Core::boot_with(Boot {
        home: Some(home),
        models: Some(m.clone()),
        ..Default::default()
    })
    .await;
    let proj = core.tmp.path().join("proj");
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
    let picture = json!({
        "id": "ref", "path": "media/ref.png", "kind": "image", "durationFrames": 1, "srcFps": 30, "width": 1,
        "height": 1, "hasAudio": false, "vfr": false, "proxy": null, "meta": {}
    });
    let r = core
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": [
                {"op": "addAsset", "asset": asset_json()}, {"op": "addAsset", "asset": picture}
            ]})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    Bench {
        core,
        m,
        got,
        pips,
        proj,
    }
}

/// Records `peft` in model `id`'s install marker (`yes`), or takes it out (a family installed before 2c).
fn with_peft(m: &Models, id: &str, yes: bool) {
    let path = m.paths.marker(id);
    let mut marker: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let mut packages: Vec<Value> = PACKAGES.iter().map(|p| json!(p)).collect();
    if yes {
        packages.push(json!("peft>=0.17"));
    }
    marker["packages"] = json!(packages);
    std::fs::write(&path, marker.to_string()).unwrap();
}

/// A small, well-formed safetensors file.
fn safetensors(tag: u8) -> Vec<u8> {
    let header = br#"{"w":{"dtype":"U8","shape":[4],"data_offsets":[0,4]}}"#;
    let mut out = (header.len() as u64).to_le_bytes().to_vec();
    out.extend_from_slice(header);
    out.extend_from_slice(&[tag; 4]);
    out
}

impl Bench {
    async fn generate(&self, model: &str, addons: Value) -> Resp {
        self.core
            .api(
                "POST",
                "/api/generate",
                Some(json!({"model": model, "inputs": {"prompt": "a fox"}, "addons": addons, "actor": agent()})),
            )
            .await
    }

    /// The job's end, for a generation that was accepted.
    async fn done(&self, model: &str, addons: Value) -> Value {
        let r = self.generate(model, addons).await;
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
        let j = self
            .core
            .api("GET", &format!("/api/jobs/{id}"), None)
            .await
            .json();
        panic!("job {id} did not end: {j}");
    }

    /// The refusal code of a generation that must be refused.
    async fn refused(&self, model: &str, addons: Value) -> String {
        let r = self.generate(model, addons).await;
        assert_eq!(r.status, 400, "{}", r.text());
        assert_eq!(r.json()["error"]["code"], "AddonRefused", "{}", r.text());
        assert!(
            r.json()["error"]["message"]
                .as_str()
                .is_some_and(|m| !m.is_empty())
        );
        r.json()["error"]["whyCode"].as_str().unwrap().to_string()
    }

    /// The `uv pip install` calls that installed peft.
    fn peft_installs(&self) -> Vec<Vec<String>> {
        self.pips
            .lock()
            .unwrap()
            .iter()
            .filter(|a| {
                a.get(1).map(String::as_str) == Some("install")
                    && a.iter().any(|x| x.starts_with("peft"))
            })
            .cloned()
            .collect()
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

    async fn asset(&self, id: &str) -> Value {
        let p = self.core.get("/api/project").await.json();
        p["project"]["assets"][id].clone()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn addon_unknown() {
    let b = bench(32.0).await;
    let code = b.refused("z-image-turbo", json!([{"id": "nope"}])).await;
    assert_eq!(code, "addonUnknown");
    assert!(b.runs().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn addon_blocked() {
    let b = bench(32.0).await;
    put_addon(&b.m, "bad", "lora", Z_BASE, json!({}));
    let dir = b.m.paths.registry_addons();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("blocked.json"),
        json!([{"sha256": SHA, "why": "malware"}]).to_string(),
    )
    .unwrap();
    assert_eq!(
        b.refused("z-image-turbo", json!([{"id": "bad"}])).await,
        "addonBlocked"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn addon_other_base() {
    let b = bench(32.0).await;
    put_addon(
        &b.m,
        "other",
        "lora",
        "black-forest-labs/FLUX.1-dev",
        json!({}),
    );
    assert_eq!(
        b.refused("z-image-turbo", json!([{"id": "other"}])).await,
        "addonOtherBase"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn addon_kind_not_taken() {
    let b = bench(32.0).await;
    // Z-Image takes LoRAs only.
    put_addon(
        &b.m,
        "cn",
        "controlnet",
        Z_BASE,
        json!({"class": "ControlNetModel"}),
    );
    assert_eq!(
        b.refused("z-image-turbo", json!([{"id": "cn", "image": "ref"}]))
            .await,
        "addonKindNotTaken"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn addon_needs_image() {
    let b = bench(32.0).await;
    put_addon(
        &b.m,
        "cn",
        "controlnet",
        CTL_BASE,
        json!({"class": "ControlNetModel"}),
    );
    put_addon(
        &b.m,
        "ip",
        "ipadapter",
        CTL_BASE,
        json!({"encoder": "image_encoder"}),
    );
    assert_eq!(
        b.refused("ctl-test", json!([{"id": "cn"}])).await,
        "addonNeedsImage"
    );
    assert_eq!(
        b.refused("ctl-test", json!([{"id": "ip"}])).await,
        "addonNeedsImage"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn image_asset_must_be_an_image() {
    let b = bench(32.0).await;
    put_addon(
        &b.m,
        "cn",
        "controlnet",
        CTL_BASE,
        json!({"class": "ControlNetModel"}),
    );
    // `av` is a video; `ghost` is no asset of the project.
    for image in ["av", "ghost"] {
        assert_eq!(
            b.refused("ctl-test", json!([{"id": "cn", "image": image}]))
                .await,
            "addonNeedsImage",
            "{image}"
        );
    }
    b.done("ctl-test", json!([{"id": "cn", "image": "ref"}]))
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn addon_mode() {
    let b = bench(32.0).await;
    put_addon(
        &b.m,
        "union",
        "controlnet",
        CTL_BASE,
        json!({"class": "ControlNetUnionModel", "modes": ["canny", "depth"]}),
    );
    // A union ControlNet whose record names no modes cannot be used at all.
    put_addon(
        &b.m,
        "bare",
        "controlnet",
        CTL_BASE,
        json!({"class": "ControlNetUnionModel"}),
    );
    assert_eq!(
        b.refused("ctl-test", json!([{"id": "union", "image": "ref"}]))
            .await,
        "addonMode"
    );
    assert_eq!(
        b.refused(
            "ctl-test",
            json!([{"id": "union", "image": "ref", "mode": "pose"}])
        )
        .await,
        "addonMode"
    );
    assert_eq!(
        b.refused(
            "ctl-test",
            json!([{"id": "bare", "image": "ref", "mode": "canny"}])
        )
        .await,
        "addonMode"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn addon_strength() {
    let b = bench(32.0).await;
    put_addon(&b.m, "style", "lora", CTL_BASE, json!({}));
    put_addon(
        &b.m,
        "cn",
        "controlnet",
        CTL_BASE,
        json!({"class": "ControlNetModel"}),
    );
    put_addon(
        &b.m,
        "ip",
        "ipadapter",
        CTL_BASE,
        json!({"encoder": "image_encoder"}),
    );
    for bad in [
        json!({"id": "style", "strength": 2.5}),
        json!({"id": "style", "strength": -0.1}),
        json!({"id": "cn", "image": "ref", "strength": 2.1}),
        json!({"id": "ip", "image": "ref", "strength": 1.1}),
        json!({"id": "cn", "image": "ref", "start": 0.5, "end": 0.5}),
        json!({"id": "cn", "image": "ref", "start": -0.1}),
        json!({"id": "cn", "image": "ref", "end": 1.5}),
        json!({"id": "style", "start": 0.2}),
    ] {
        assert_eq!(
            b.refused("ctl-test", json!([bad.clone()])).await,
            "addonStrength",
            "{bad}"
        );
    }
    // The edges of the ranges are allowed.
    b.done(
        "ctl-test",
        json!([{"id": "style", "strength": 2.0}, {"id": "ip", "image": "ref", "strength": 1.0}]),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn addon_too_many() {
    let b = bench(32.0).await;
    for n in 0..6 {
        put_addon(&b.m, &format!("l{n}"), "lora", CTL_BASE, json!({}));
    }
    for n in 0..2 {
        put_addon(
            &b.m,
            &format!("c{n}"),
            "controlnet",
            CTL_BASE,
            json!({"class": "ControlNetModel"}),
        );
        put_addon(
            &b.m,
            &format!("i{n}"),
            "ipadapter",
            CTL_BASE,
            json!({"encoder": "image_encoder"}),
        );
    }
    let six: Vec<Value> = (0..6).map(|n| json!({"id": format!("l{n}")})).collect();
    assert_eq!(b.refused("ctl-test", json!(six)).await, "addonTooMany");
    assert_eq!(
        b.refused(
            "ctl-test",
            json!([{"id": "c0", "image": "ref"}, {"id": "c1", "image": "ref"}])
        )
        .await,
        "addonTooMany"
    );
    assert_eq!(
        b.refused(
            "ctl-test",
            json!([{"id": "i0", "image": "ref"}, {"id": "i1", "image": "ref"}])
        )
        .await,
        "addonTooMany"
    );
    // The same add-on twice: refused as such (the engine cannot load it twice).
    assert_eq!(
        b.refused(
            "ctl-test",
            json!([{"id": "c0", "image": "ref"}, {"id": "c0", "image": "ref"}])
        )
        .await,
        "addonTwice"
    );
    assert_eq!(
        b.refused(
            "ctl-test",
            json!([{"id": "l0"}, {"id": "l1"}, {"id": "l0", "strength": 0.5}])
        )
        .await,
        "addonTwice"
    );
    assert!(b.runs().is_empty());
    // Five LoRAs are fine.
    b.done("ctl-test", json!(six[..5])).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn addon_not_family() {
    let b = bench(32.0).await;
    put_addon(&b.m, "style", "lora", Z_BASE, json!({}));
    // A runner model (no family) takes no add-ons: whatever the add-on is.
    install(&b.m, "runner-test");
    assert_eq!(
        b.refused("runner-test", json!([{"id": "style"}])).await,
        "addonNotFamily"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn resolves_paths_and_defaults() {
    let b = bench(32.0).await;
    put_addon(
        &b.m,
        "style",
        "lora",
        CTL_BASE,
        json!({"weight": "sub/lora.safetensors"}),
    );
    put_addon(
        &b.m,
        "union",
        "controlnet",
        CTL_BASE,
        json!({"class": "ControlNetUnionModel", "modes": ["canny", "depth"], "weight": null}),
    );
    put_addon(
        &b.m,
        "ip",
        "ipadapter",
        CTL_BASE,
        json!({"weight": "sdxl_models/ip.safetensors", "encoder": "sdxl_models/image_encoder"}),
    );
    b.done(
        "ctl-test",
        json!([
            {"id": "style"},
            {"id": "union", "image": "ref", "mode": "depth", "start": 0.1, "end": 0.9, "strength": 1.2},
            {"id": "ip", "image": "ref"}
        ]),
    )
    .await;
    let run = &b.runs()[0];
    let entries = run["inputs"]["addons"].as_array().unwrap();
    assert_eq!(entries.len(), 3, "{run}");
    let dir = |id: &str| {
        b.m.paths
            .addons()
            .join(id)
            .join("files")
            .to_string_lossy()
            .to_string()
    };
    let image = ovs_core::import::resolve(&b.proj, "media/ref.png")
        .to_string_lossy()
        .to_string();

    let style = &entries[0];
    assert_eq!(style["id"], "style");
    assert_eq!(style["kind"], "lora");
    assert_eq!(style["dir"], json!(dir("style")));
    assert_eq!(style["weight"], "sub/lora.safetensors");
    assert_eq!(style["strength"], 1.0);

    let cn = &entries[1];
    assert_eq!(cn["kind"], "controlnet");
    assert_eq!(cn["dir"], json!(dir("union")));
    assert_eq!(cn["class"], "ControlNetUnionModel");
    assert_eq!(cn["modes"], json!(["canny", "depth"]));
    assert_eq!(cn["mode"], "depth");
    assert_eq!(cn["image"], json!(image));
    assert_eq!(cn["strength"], 1.2);
    assert_eq!(cn["start"], 0.1);
    assert_eq!(cn["end"], 0.9);

    let ip = &entries[2];
    assert_eq!(ip["kind"], "ipadapter");
    assert_eq!(ip["weight"], "sdxl_models/ip.safetensors");
    assert_eq!(ip["encoder"], "sdxl_models/image_encoder");
    assert_eq!(ip["image"], json!(image));
    // Defaults: IP-Adapter 0.6, the whole run.
    assert_eq!(ip["strength"], 0.6);
    assert_eq!(ip["start"], 0.0);
    assert_eq!(ip["end"], 1.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn controlnet_default_strength_and_no_addons_no_key() {
    let b = bench(32.0).await;
    put_addon(
        &b.m,
        "cn",
        "controlnet",
        CTL_BASE,
        json!({"class": "ControlNetModel"}),
    );
    b.done("ctl-test", json!([{"id": "cn", "image": "ref"}]))
        .await;
    b.done("ctl-test", json!([])).await;
    let runs = b.runs();
    assert_eq!(
        runs[0]["inputs"]["addons"][0]["strength"], 0.8,
        "{}",
        runs[0]
    );
    // Without add-ons the engine's inputs are what they were.
    assert!(runs[1]["inputs"].get("addons").is_none(), "{}", runs[1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn vram_need_counts_addons() {
    let b = bench(8.0).await;
    put_addon(
        &b.m,
        "heavy",
        "lora",
        Z_BASE,
        json!({"files": [{"path": "a.safetensors", "sha256": SHA, "bytes": 3_000_000_000u64}]}),
    );
    b.done("z-image-turbo", json!([])).await;
    b.done("z-image-turbo", json!([{"id": "heavy"}])).await;
    let runs = b.runs();
    let rank = |r: &Value| {
        ["q4", "q6", "q8", "fp8", "bf16"]
            .iter()
            .position(|v| *v == r["pick"]["transformer"]["variant"])
            .unwrap()
    };
    assert!(
        rank(&runs[1]) < rank(&runs[0]),
        "with 3 GB of add-on a smaller variant is picked: {} then {}",
        runs[0]["pick"],
        runs[1]["pick"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn made_snapshot_on_imported_asset() {
    let b = bench(32.0).await;
    put_addon(
        &b.m,
        "style",
        "lora",
        CTL_BASE,
        json!({"name": "Pixel Style", "licence": "cc-by-4.0", "page": "https://huggingface.co/org/pixel"}),
    );
    put_addon(
        &b.m,
        "other",
        "lora",
        CTL_BASE,
        json!({"licence": "cc-by-nc-4.0", "licenceName": "CC BY-NC 4.0", "source": "file"}),
    );
    let job = b
        .done(
            "ctl-test",
            json!([{"id": "style", "strength": 0.7}, {"id": "other"}]),
        )
        .await;
    let aid = job["result"]["assets"][0].as_str().unwrap();
    let made = b.asset(aid).await["meta"]["made"].clone();
    assert_eq!(made["model"], "ctl-test", "{made}");
    assert_eq!(made["modelName"], "Control Test");
    assert_eq!(made["licenceName"], "Apache License 2.0", "{made}");
    assert_eq!(made["licence"], "Apache-2.0");
    assert_eq!(made["label"], json!({"use": "commercial", "credit": false}));
    assert_eq!(made["page"], format!("https://huggingface.co/{CTL_BASE}"));
    let addons = made["addons"].as_array().unwrap();
    assert_eq!(addons.len(), 2, "{made}");
    assert_eq!(
        addons[0],
        json!({
            "id": "style", "name": "Pixel Style", "kind": "lora", "strength": 0.7, "licence": "cc-by-4.0",
            "label": {"use": "commercial", "credit": true}, "page": "https://huggingface.co/org/pixel"
        })
    );
    assert_eq!(addons[1]["licenceName"], "CC BY-NC 4.0", "{made}");
    assert_eq!(
        addons[1]["label"],
        json!({"use": "nonCommercial", "credit": true}),
        "{made}"
    );
    assert!(addons[1].get("page").is_none(), "{made}");
    // The later thumbnail or waveform job does not lose it.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(b.asset(aid).await["meta"]["made"], made);
}

#[tokio::test(flavor = "multi_thread")]
async fn made_without_addons_still_has_model_and_label() {
    let b = bench(32.0).await;
    let job = b.done("z-image-turbo", json!([])).await;
    let aid = job["result"]["assets"][0].as_str().unwrap();
    let made = b.asset(aid).await["meta"]["made"].clone();
    assert_eq!(made["model"], "z-image-turbo", "{made}");
    assert_eq!(made["modelName"], "Z-Image Turbo", "{made}");
    assert_eq!(made["licence"], "Apache-2.0");
    assert_eq!(made["label"], json!({"use": "commercial", "credit": false}));
    assert_eq!(made["addons"], json!([]));
    assert_eq!(made["page"], format!("https://huggingface.co/{Z_BASE}"));
}

#[tokio::test(flavor = "multi_thread")]
async fn removed_addon_refused_later() {
    let b = bench(32.0).await;
    put_addon(&b.m, "style", "lora", Z_BASE, json!({"licence": "mit"}));
    let job = b.done("z-image-turbo", json!([{"id": "style"}])).await;
    let aid = job["result"]["assets"][0].as_str().unwrap().to_string();
    std::fs::remove_dir_all(b.m.paths.addons().join("style")).unwrap();
    assert_eq!(
        b.refused("z-image-turbo", json!([{"id": "style"}])).await,
        "addonUnknown"
    );
    // The picture it made still says what it was made with.
    let made = b.asset(&aid).await["meta"]["made"].clone();
    assert_eq!(made["addons"][0]["id"], "style", "{made}");
    assert_eq!(made["addons"][0]["licence"], "mit");
}

/// I1: a LoRA the user adds from their disk works on a family installed before 2c (no peft in its environment): the
/// first run that uses a LoRA installs peft there, once, and leaves the packages that are there.
#[tokio::test(flavor = "multi_thread")]
async fn lora_from_a_file_gets_peft_on_an_older_family() {
    let b = bench(32.0).await;
    with_peft(&b.m, "z-image-turbo", false);
    let dir = b.core.tmp.path().join("내 로라 files");
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("pixel style.safetensors");
    std::fs::write(&src, safetensors(9)).unwrap();
    let r = b
        .core
        .post(
            "/api/addons/import",
            json!({"path": src.to_string_lossy(), "kind": "lora", "family": "z-image-turbo", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    // Importing installs nothing; a run without a LoRA neither.
    b.done("z-image-turbo", json!([])).await;
    assert!(b.peft_installs().is_empty(), "{:?}", b.pips.lock().unwrap());

    b.done("z-image-turbo", json!([{"id": id}])).await;
    b.done("z-image-turbo", json!([{"id": id, "strength": 0.5}]))
        .await;
    let p = b.peft_installs();
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(p[0].iter().any(|a| a.starts_with("peft==")), "{p:?}");
    assert!(!p[0].contains(&"torch".to_string()), "{p:?}");
    let marker: Value =
        serde_json::from_slice(&std::fs::read(b.m.paths.marker("z-image-turbo")).unwrap()).unwrap();
    assert!(
        marker["packages"]
            .as_array()
            .unwrap()
            .contains(&json!("peft>=0.17")),
        "{marker}"
    );
    // The runs with the LoRA had it applied.
    let runs = b.runs();
    assert_eq!(runs.len(), 3, "{runs:?}");
    assert_eq!(runs[1]["inputs"]["addons"][0]["id"], json!(id));
}

/// I3: an add-on entry with a key OVS does not know (`weight` for `strength`) is refused, never run at a default.
#[tokio::test(flavor = "multi_thread")]
async fn unknown_addon_key_refused() {
    let b = bench(32.0).await;
    put_addon(&b.m, "style", "lora", CTL_BASE, json!({}));
    let r = b
        .generate("ctl-test", json!([{"id": "style", "weight": 0.5}]))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let msg = r.json()["error"]["message"].as_str().unwrap().to_string();
    assert!(
        msg.starts_with("addons: unknown field") && msg.contains("weight"),
        "{msg}"
    );
    assert!(b.runs().is_empty());
}

/// M1: an agent-made family runs its own code, which does not apply add-ons: refused with its own code, and its
/// model lists no add-on kinds, whatever its family.json claims.
#[tokio::test(flavor = "multi_thread")]
async fn agent_family_takes_no_addons() {
    let b = bench(32.0).await;
    put_addon(&b.m, "style", "lora", CTL_BASE, json!({}));
    assert_eq!(
        b.refused("agent-fam", json!([{"id": "style"}])).await,
        "addonAgentFamily"
    );
    let r = b.generate("agent-fam", json!([{"id": "style"}])).await;
    let msg = r.json()["error"]["message"].as_str().unwrap().to_string();
    assert!(
        msg.contains("agent") && msg.contains("Agent Family"),
        "{msg}"
    );
    assert!(b.runs().is_empty());
    let list = b.core.get("/api/models").await.json();
    let me = list["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "agent-fam")
        .expect("listed")
        .clone();
    let a = &me["addons"];
    assert_eq!(
        (
            a["lora"].clone(),
            a["controlnet"].clone(),
            a["ipadapter"].clone()
        ),
        (json!(false), json!(false), json!(false)),
        "{me}"
    );
}

/// M4: an installed adult add-on is refused by id while Settings hides adult add-ons; with them shown it runs.
#[tokio::test(flavor = "multi_thread")]
async fn adult_addon_refused_while_hidden() {
    let b = bench(32.0).await;
    put_addon(&b.m, "spicy", "lora", CTL_BASE, json!({"adult": true}));
    assert_eq!(
        b.refused("ctl-test", json!([{"id": "spicy"}])).await,
        "addonAdultOff"
    );
    assert!(b.runs().is_empty());
    ovs_core::settings::save_settings(
        &b.m.paths.home,
        &ovs_core::settings::Settings {
            show_adult_addons: true,
            ..Default::default()
        },
    )
    .unwrap();
    b.done("ctl-test", json!([{"id": "spicy"}])).await;
}

/// M2: a ControlNet whose class the family's pipeline cannot pair with is refused before anything loads.
#[tokio::test(flavor = "multi_thread")]
async fn unpaired_controlnet_refused_before_the_run() {
    let b = bench(32.0).await;
    put_addon(
        &b.m,
        "flux-cn",
        "controlnet",
        CTL_BASE,
        json!({"class": "FluxControlNetModel"}),
    );
    assert_eq!(
        b.refused("ctl-test", json!([{"id": "flux-cn", "image": "ref"}]))
            .await,
        "addonUnpaired"
    );
    assert!(b.runs().is_empty());
}

/// A control map asset (stage 2d, Decision 3) of the picture `ref`, made by `detector` with `label`.
async fn put_control_map(b: &Bench, id: &str, kind: &str, control: Value) {
    std::fs::write(b.proj.join("media").join(format!("{id}.png")), PNG).unwrap();
    let mut c = json!({"kind": kind, "settings": {}, "from": {"asset": "ref"}});
    for (k, v) in control.as_object().unwrap() {
        c[k] = v.clone();
    }
    let asset = json!({
        "id": id, "path": format!("media/{id}.png"), "kind": "image", "durationFrames": 1, "srcFps": 30, "width": 1,
        "height": 1, "hasAudio": false, "vfr": false, "proxy": null, "meta": {"control": c}, "role": "control",
        "of": "ref"
    });
    let r = b
        .core
        .api(
            "POST",
            "/api/ops",
            Some(json!({"actor": human(), "ops": [{"op": "addAsset", "asset": asset}]})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dwpose_guide_is_kept_and_makes_the_result_non_commercial() {
    let b = bench(32.0).await;
    put_addon(
        &b.m,
        "openpose",
        "controlnet",
        CTL_BASE,
        json!({"class": "ControlNetModel", "name": "OpenPose SDXL"}),
    );
    put_control_map(
        &b,
        "map",
        "pose",
        json!({
            "detector": "dwpose", "detectorName": "DWPose (body, hands and face)",
            "licence": "apache-2.0 (weights); COCO-WholeBody CC BY-NC data",
            "licenceName": "COCO-WholeBody (CC BY-NC 4.0) training data",
            "label": {"use": "nonCommercial", "credit": false}
        }),
    )
    .await;
    let job = b
        .done("ctl-test", json!([{"id": "openpose", "image": "map"}]))
        .await;
    // The engine is told the map's kind (a normal map is padded with the neutral colour).
    let entry = &b.runs()[0]["inputs"]["addons"][0];
    assert_eq!(entry["controlKind"], "pose", "{entry}");
    let aid = job["result"]["assets"][0].as_str().unwrap();
    let made = b.asset(aid).await["meta"]["made"].clone();
    assert_eq!(
        made["guides"],
        json!([{
            "asset": "map", "kind": "pose", "detector": "dwpose", "name": "DWPose (body, hands and face)",
            "licence": "apache-2.0 (weights); COCO-WholeBody CC BY-NC data",
            "licenceName": "COCO-WholeBody (CC BY-NC 4.0) training data",
            "label": {"use": "nonCommercial", "credit": false}
        }]),
        "{made}"
    );
    // The model's own label stays; the result's status is the strictest of model, add-ons and guides.
    assert_eq!(made["label"], json!({"use": "commercial", "credit": false}));
    assert_eq!(
        made["status"],
        json!({"use": "nonCommercial", "credit": false}),
        "{made}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plain_picture_and_an_own_map_add_no_licence_burden() {
    let b = bench(32.0).await;
    put_addon(
        &b.m,
        "canny",
        "controlnet",
        CTL_BASE,
        json!({"class": "ControlNetModel", "name": "Canny SDXL"}),
    );
    put_control_map(
        &b,
        "edges",
        "edges",
        json!({"licence": "OVS", "label": {"use": "commercial", "credit": false}}),
    )
    .await;
    let job = b
        .done("ctl-test", json!([{"id": "canny", "image": "edges"}]))
        .await;
    let aid = job["result"]["assets"][0].as_str().unwrap();
    let made = b.asset(aid).await["meta"]["made"].clone();
    assert_eq!(made["guides"][0]["kind"], "edges", "{made}");
    assert_eq!(
        made["status"],
        json!({"use": "commercial", "credit": false}),
        "{made}"
    );
    // A picture that is not a control map is no guide, and its entry has no kind.
    let job = b
        .done("ctl-test", json!([{"id": "canny", "image": "ref"}]))
        .await;
    assert!(
        b.runs()[1]["inputs"]["addons"][0]
            .get("controlKind")
            .is_none()
    );
    let aid = job["result"]["assets"][0].as_str().unwrap();
    assert_eq!(b.asset(aid).await["meta"]["made"]["guides"], json!([]));
}

/// In a models' folder outside the home an add-on is known by its bytes, not by what stands beside them, and a family by
/// the files of its variants.
#[tokio::test(flavor = "multi_thread")]
async fn in_a_folder_an_addon_and_a_family_are_known_by_their_bytes() {
    let b = bench(32.0).await;
    let (home, t) = (&b.m.paths.home, Tmp::new("ovs-other drive-"));
    let sha = |b: &[u8]| crate::models::sha(b);
    let good = safetensors(1);
    let file =
        |s: String| json!({"files": [{"path": "a.safetensors", "sha256": s, "bytes": good.len()}]});
    put_addon(&b.m, "style", "lora", Z_BASE, file(sha(&good)));
    crate::model_move::put(&home.join("addons/style/files/a.safetensors"), &good);
    let family = b.m.family("z-image-turbo").unwrap();
    let vae = &family.parts["vae"].variants[0].files;
    let snapshot = |hub: PathBuf| {
        let repo = format!("models--{}", vae.repo.replace('/', "--"));
        hub.join(repo)
            .join("snapshots")
            .join(vae.revision.as_ref().unwrap())
    };
    crate::model_move::put(
        &snapshot(home.join("models/hf/hub")).join("config.json"),
        b"{}",
    );
    let to = t.path().join("models");
    crate::model_move::moved(home, &to);
    let style = json!([{"id": "style"}]);
    b.done("z-image-turbo", style.clone()).await;
    let error = async || {
        let r = b.generate("z-image-turbo", style.clone()).await;
        assert_eq!(r.status, 200, "{}", r.text());
        let j = crate::models::job_done(&b.core, r.json()["id"].as_str().unwrap()).await;
        json!({"code": j["errorCode"], "message": j["error"]})
    };
    let at = to.join("addons/style/files");
    // Other bytes; another file beside it; the blocked file under a record that names another SHA-256.
    std::fs::write(at.join("a.safetensors"), safetensors(2)).unwrap();
    assert_eq!(error().await["code"], "AddonNotUsed");
    std::fs::write(at.join("a.safetensors"), &good).unwrap();
    std::fs::write(at.join("a.py"), "x").unwrap();
    assert_eq!(error().await["code"], "AddonNotUsed");
    std::fs::remove_file(at.join("a.py")).unwrap();
    // Its weight or its picture encoder is no file that was looked at; its folder is a link to another.
    for over in [
        json!({"weight": "../../a.safetensors"}),
        json!({"encoder": "../encoder"}),
    ] {
        let mut v = file(sha(&good));
        for (k, x) in over.as_object().unwrap() {
            v[k] = x.clone();
        }
        put_addon(&b.m, "style", "lora", Z_BASE, v);
        assert_eq!(error().await["code"], "AddonNotUsed", "{over}");
    }
    put_addon(&b.m, "style", "lora", Z_BASE, file(sha(&good)));
    let elsewhere = t.path().join("elsewhere");
    std::fs::rename(&at, &elsewhere).unwrap();
    crate::model_move::junction(&elsewhere, &at.components().collect::<PathBuf>());
    assert_eq!(error().await["code"], "AddonNotUsed");
    std::fs::remove_dir(&at)
        .or_else(|_| std::fs::remove_file(&at))
        .unwrap();
    std::fs::rename(&elsewhere, &at).unwrap();
    b.done("z-image-turbo", style.clone()).await;
    let list = json!([{"sha256": sha(&good), "why": "malware"}]).to_string();
    crate::model_move::put(
        &b.m.paths.registry_addons().join("blocked.json"),
        list.as_bytes(),
    );
    put_addon(&b.m, "style", "lora", Z_BASE, file(SHA.into()));
    let e = error().await;
    assert_eq!(e["code"], "AddonNotUsed");
    assert!(e["message"].as_str().unwrap().contains("malware"), "{e}");

    std::fs::write(snapshot(to.join("hf/hub")).join("config.json"), b"[]").unwrap();
    let r = b.generate("z-image-turbo", json!([])).await;
    let j = crate::models::job_done(&b.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["errorCode"], "ModelNotChecked", "{j}");
    assert_eq!(b.runs().len(), 2);
}
