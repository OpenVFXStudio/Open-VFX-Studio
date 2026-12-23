//! Installing, importing and removing add-ons (stage 2c, Decisions 2, 3, 7 to 12): who may install what (the models'
//! consent rules), what is downloaded (exactly the chosen files at the pinned commit), and that nothing unchecked is
//! ever kept (headers, SHA-256s, the blocked list). No Python, GPU or download is used: the engine's fetch is faked and
//! writes the test's small safetensors files.
use crate::common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use common::*;
use ovs_core::models::Models;
use ovs_core::process::{BoxFuture, ChildProc, SpawnSpec, Spawned, Spawner};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const BASE: &str = "stabilityai/stable-diffusion-xl-base-1.0";
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const FAMILY: &str = "sdxl-test";

/// A small, well-formed safetensors file whose data is `tag` (so each one hashes differently).
fn safetensors(tag: u8) -> Vec<u8> {
    let header = br#"{"w":{"dtype":"U8","shape":[4],"data_offsets":[0,4]}}"#;
    let mut out = (header.len() as u64).to_le_bytes().to_vec();
    out.extend_from_slice(header);
    out.extend_from_slice(&[tag; 4]);
    out
}

fn sha_of(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A 1×1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

// --- Hugging Face, faked ------------------------------------------------------------------------------------------

/// One repository: its card and its files (what the fake engine's fetch writes).
#[derive(Clone)]
struct Repo {
    gated: bool,
    license: &'static str,
    base: &'static str,
    instance_prompt: Option<&'static str>,
    files: Vec<(&'static str, Vec<u8>)>,
}

fn lora(files: Vec<(&'static str, Vec<u8>)>) -> Repo {
    Repo {
        gated: false,
        license: "apache-2.0",
        base: BASE,
        instance_prompt: None,
        files,
    }
}

fn repos() -> HashMap<&'static str, Repo> {
    let mut r = HashMap::new();
    r.insert(
        "acme/style-lora",
        Repo {
            instance_prompt: Some("acme style"),
            files: vec![
                ("style.safetensors", safetensors(1)),
                ("README.md", b"# style".to_vec()),
                ("sample.png", PNG.to_vec()),
            ],
            ..lora(vec![])
        },
    );
    r.insert(
        "acme/mixed-lora",
        Repo {
            license: "mit",
            ..lora(vec![
                ("lora.safetensors", safetensors(2)),
                ("lora.ckpt", b"PICKLE".to_vec()),
                ("lora.bin", b"PICKLE".to_vec()),
                ("extra.pkl", b"PICKLE".to_vec()),
            ])
        },
    );
    r.insert(
        "acme/pickle-only",
        lora(vec![("lora.ckpt", b"PICKLE".to_vec())]),
    );
    r.insert(
        "acme/nsfw-style",
        lora(vec![("style.safetensors", safetensors(3))]),
    );
    r.insert(
        "acme/gated-lora",
        Repo {
            gated: true,
            ..lora(vec![("g.safetensors", safetensors(4))])
        },
    );
    r.insert(
        "acme/bad-lora",
        lora(vec![(
            "bad.safetensors",
            b"\x08\0\0\0\0\0\0\0not json".to_vec(),
        )]),
    );
    r.insert(
        "acme/blocked-lora",
        lora(vec![("evil.safetensors", safetensors(66))]),
    );
    r.insert(
        "acme/verified-lora",
        lora(vec![("v.safetensors", safetensors(5))]),
    );
    // Hugging Face serves other bytes than the verified list pinned.
    r.insert(
        "acme/tampered-lora",
        lora(vec![("t.safetensors", safetensors(7))]),
    );
    r.insert(
        "acme/adult-verified",
        lora(vec![("a.safetensors", safetensors(8))]),
    );
    r.insert(
        "acme/flux-lora",
        Repo {
            base: "black-forest-labs/FLUX.1-dev",
            ..lora(vec![("f.safetensors", safetensors(9))])
        },
    );
    r.insert(
        "acme/multi",
        lora(vec![
            ("a-flux.safetensors", safetensors(20)),
            ("b-sdxl.safetensors", safetensors(21)),
        ]),
    );
    // A file name that is not a plain path.
    r.insert(
        "acme/odd-names",
        lora(vec![("sub\\evil.safetensors", safetensors(22))]),
    );
    r.insert(
        "acme/canny-cn",
        lora(vec![
            (
                "config.json",
                br#"{"_class_name": "ControlNetModel", "in_channels": 4}"#.to_vec(),
            ),
            ("diffusion_pytorch_model.safetensors", safetensors(10)),
            ("diffusion_pytorch_model.bin", b"PICKLE".to_vec()),
        ]),
    );
    // A Flux ControlNet: an SDXL family has no pipeline for it.
    r.insert(
        "acme/flux-cn",
        lora(vec![
            (
                "config.json",
                br#"{"_class_name": "FluxControlNetModel"}"#.to_vec(),
            ),
            ("diffusion_pytorch_model.safetensors", safetensors(11)),
        ]),
    );
    // A union ControlNet whose config.json names the plain class (as xinsir's does); its verified entry knows better.
    r.insert(
        "acme/union-cn",
        lora(vec![
            ("config.json", UNION_CONFIG.to_vec()),
            ("diffusion_pytorch_model.safetensors", safetensors(12)),
        ]),
    );
    // An IP-Adapter's files, in a repository OVS has not verified.
    r.insert(
        "acme/ip-adapter",
        lora(vec![
            ("ip-adapter_sd15.safetensors", safetensors(13)),
            ("image_encoder/config.json", b"{}".to_vec()),
            ("image_encoder/model.safetensors", safetensors(14)),
        ]),
    );
    // A collection not flagged adult, one of whose files is; and one whose every file is.
    r.insert(
        "acme/collection",
        lora(vec![
            ("calm-style.safetensors", safetensors(15)),
            ("poses/NSFW-pose.safetensors", safetensors(16)),
        ]),
    );
    r.insert(
        "acme/all-spicy",
        lora(vec![
            ("nude-a.safetensors", safetensors(17)),
            ("lewd-b.safetensors", safetensors(18)),
        ]),
    );
    r
}

const UNION_CONFIG: &[u8] = br#"{"_class_name": "ControlNetModel", "num_control_type": 6}"#;

struct Hub {
    repos: Mutex<HashMap<&'static str, Repo>>,
    /// A repository's commit when it is not [`SHA`] (one that changed on Hugging Face).
    shas: Mutex<HashMap<String, String>>,
    urls: Mutex<Vec<String>>,
}

impl Hub {
    fn new() -> Arc<Hub> {
        Arc::new(Hub {
            repos: Mutex::new(repos()),
            shas: Mutex::new(HashMap::new()),
            urls: Mutex::new(vec![]),
        })
    }
    /// The repository changes on Hugging Face: a new commit, and (when given) other files.
    fn change(&self, repo: &'static str, sha: &str, files: Option<Vec<(&'static str, Vec<u8>)>>) {
        self.shas
            .lock()
            .unwrap()
            .insert(repo.to_string(), sha.to_string());
        if let Some(f) = files {
            self.repos.lock().unwrap().get_mut(repo).unwrap().files = f;
        }
    }
    fn file(&self, repo: &str, path: &str) -> Option<Vec<u8>> {
        self.repos
            .lock()
            .unwrap()
            .get(repo)?
            .files
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, b)| b.clone())
    }
}

impl ovs_core::agent_install::Fetch for Hub {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        self.urls.lock().unwrap().push(url.to_string());
        // A search (the store's cards): the collection, whatever was asked.
        if url.contains("/api/models?") {
            return Ok(serde_json::to_vec(
                &json!([{"id": "acme/collection", "downloads": 5, "tags": [],
                "cardData": {"license": "apache-2.0"}}]),
            )
            .unwrap());
        }
        if let Some(rest) = url.split("/api/models/").nth(1) {
            let id = rest.split('?').next().unwrap();
            let Some(r) = self.repos.lock().unwrap().get(id).cloned() else {
                return Err(std::io::Error::other(format!("404 {url}")));
            };
            let siblings: Vec<Value> = r
                .files
                .iter()
                .map(|(p, b)| json!({"rfilename": p, "size": b.len()}))
                .collect();
            let mut card = json!({"license": r.license, "base_model": r.base});
            if let Some(p) = r.instance_prompt {
                card["instance_prompt"] = json!(p);
            }
            return Ok(serde_json::to_vec(&json!({
                "id": id, "sha": self.shas.lock().unwrap().get(id).cloned().unwrap_or_else(|| SHA.into()), "gated": if r.gated { json!("auto") } else { json!(false) },
                "tags": [], "cardData": card, "siblings": siblings
            }))
            .unwrap());
        }
        // https://huggingface.co/<org>/<name>/resolve/<sha>/<path>
        if let Some(rest) = url.strip_prefix("https://huggingface.co/")
            && let Some((repo, path)) = rest.split_once("/resolve/")
        {
            let path = path.split_once('/').map_or("", |(_, p)| p);
            if let Some(b) = self.file(repo, path) {
                return Ok(b);
            }
        }
        Err(std::io::Error::other(format!("no canned answer for {url}")))
    }
    fn get_bearer(&self, url: &str, _token: &str) -> std::io::Result<Vec<u8>> {
        self.get(url)
    }
    fn head_bearer(&self, _url: &str, _token: &str) -> std::io::Result<u16> {
        Ok(302)
    }
}

// --- the engine environment, faked: uv (freeze, pip install) and `python -m ovs_engine fetch` --------------------

/// (program, args, stdin) of one spawn.
type Call = (String, Vec<String>, String);

#[derive(Default)]
struct Fake {
    hub: Option<Arc<Hub>>,
    calls: Arc<Mutex<Vec<Call>>>,
    constraints: Arc<Mutex<Vec<String>>>,
    /// The environment each fetch step was given (what the core set on it).
    fetch_envs: Arc<Mutex<Vec<HashMap<String, String>>>>,
}

const FREEZE: &str = "diffusers==0.43.0
huggingface-hub==1.2.0
torch==2.7.0+cu128
transformers==5.0.0
";

impl Fake {
    fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }
    /// The requests the engine's fetch step got.
    fn fetches(&self) -> Vec<Value> {
        self.calls()
            .into_iter()
            .filter(|(_, a, _)| a.iter().any(|x| x == "fetch"))
            .map(|(_, _, s)| serde_json::from_str(&s).unwrap())
            .collect()
    }
    fn peft_installs(&self) -> Vec<Vec<String>> {
        self.calls()
            .into_iter()
            .filter(|(_, a, _)| {
                a.first().map(String::as_str) == Some("pip")
                    && a.get(1).map(String::as_str) == Some("install")
                    && a.iter().any(|x| x.starts_with("peft"))
            })
            .map(|(_, a, _)| a)
            .collect()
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
        if let Some(at) = args.iter().position(|a| a == "--constraint") {
            let text = std::fs::read_to_string(&args[at + 1]).unwrap_or_default();
            self.constraints.lock().unwrap().push(text);
        }
        if args.iter().any(|x| x == "fetch") {
            self.fetch_envs.lock().unwrap().push(
                spec.env
                    .iter()
                    .map(|(k, v)| {
                        (
                            k.to_string_lossy().to_string(),
                            v.to_string_lossy().to_string(),
                        )
                    })
                    .collect(),
            );
        }
        let log = self.calls.clone();
        let hub = self.hub.clone();
        tokio::spawn(async move {
            let mut stdin = String::new();
            let fetch = args.iter().any(|x| x == "fetch");
            if fetch {
                let _ = in_r.read_to_string(&mut stdin).await;
            }
            log.lock()
                .unwrap()
                .push((program.clone(), args.clone(), stdin.clone()));
            let pip = |what: &str| {
                args.first().map(String::as_str) == Some("pip")
                    && args.get(1).map(String::as_str) == Some(what)
            };
            let code = if program == "nvidia-smi" {
                let _ = out_w.write_all(b"NVIDIA Test GPU, 24576\n").await;
                0
            } else if pip("freeze") {
                let _ = out_w.write_all(FREEZE.as_bytes()).await;
                0
            } else if pip("install") || pip("check") {
                0
            } else if fetch {
                // As huggingface_hub's snapshot_download(local_dir=...) does: the files asked for, and its own
                // bookkeeping folder.
                let req: Value = serde_json::from_str(&stdin).unwrap();
                for f in req["files"].as_array().unwrap() {
                    let dir = PathBuf::from(f["dir"].as_str().expect("a target folder"));
                    let repo = f["repo"].as_str().unwrap();
                    for p in f["allow"].as_array().unwrap() {
                        let p = p.as_str().unwrap();
                        if let Some(b) = hub.as_ref().and_then(|h| h.file(repo, p)) {
                            let to = dir.join(p);
                            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                            std::fs::write(to, b).unwrap();
                        }
                    }
                    let cache = dir.join(".cache").join("huggingface").join("download");
                    std::fs::create_dir_all(&cache).unwrap();
                    std::fs::write(cache.join("x.metadata"), "meta").unwrap();
                }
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
        let (_, err_r) = tokio::io::duplex(16);
        Ok(Spawned {
            stdin: Some(Box::new(in_w)),
            stdout: Some(Box::new(out_r)),
            stderr: Some(Box::new(err_r)),
            child: Box::new(Done(Some(rx))),
        })
    }
}

// --- the setup: an SDXL family whose model is installed, a verified list, a core ---------------------------------

struct Setup {
    core: Core,
    models: Arc<Models>,
    engine: Arc<Fake>,
    hub: Arc<Hub>,
    secrets: Arc<ovs_core::secrets::MemorySecrets>,
    shipped: PathBuf,
}

fn verified(id: &str, repo: &str, path: &str, sha256: &str, bytes: usize, adult: bool) -> Value {
    json!({
        "id": id, "name": format!("Verified {repo}"), "kind": "lora", "base": [BASE], "source": "verified",
        "repo": repo, "revision": SHA, "page": format!("https://huggingface.co/{repo}"),
        "files": [{"path": path, "sha256": sha256, "bytes": bytes}], "weight": path,
        "licence": "apache-2.0", "adult": adult, "trigger": ["verified words"]
    })
}

async fn setup() -> Setup {
    let hub = Hub::new();
    let engine = Arc::new(Fake {
        hub: Some(hub.clone()),
        ..Default::default()
    });
    let home = Tmp::new("ovs-addon-install-");
    let shipped = home.path().join("shipped");
    let recipes = shipped.join("recipes");
    // The family and its model's recipe.
    let fam = shipped.join("families").join(FAMILY);
    std::fs::create_dir_all(&fam).unwrap();
    std::fs::write(
        fam.join("family.json"),
        json!({"id": FAMILY, "name": "SDXL", "pipeline": "diffusers:StableDiffusionXLPipeline",
               "parts": {"unet": {"role": "denoiser", "variants": [
                   {"id": "bf16", "precision": "bf16", "format": "diffusers",
                    "files": {"repo": BASE, "allow": ["unet/*"], "revision": SHA}, "vramGb": 1, "diskGb": 1}]}},
               "addons": {"base": [BASE], "lora": true, "controlnet": true, "ipadapter": true}})
        .to_string(),
    )
    .unwrap();
    std::fs::create_dir_all(recipes.join(FAMILY)).unwrap();
    std::fs::write(
        recipes.join(FAMILY).join("recipe.json"),
        json!({"id": FAMILY, "name": "SDXL", "kind": "image", "capabilities": ["text-to-image"],
               "summary": "SDXL for tests.", "family": FAMILY, "license": "openrail++", "commercial": true,
               "vramGb": 8, "diskGb": 7, "python": {"torch": true, "packages": ["diffusers>=0.43"]},
               "files": [{"repo": BASE, "allow": ["model_index.json"], "revision": SHA}],
               "inputs": [{"id": "prompt", "type": "text", "label": "Prompt", "required": true}],
               "output": "image"})
        .to_string(),
    )
    .unwrap();
    // The verified list that ships.
    let bundled = shipped.join("addons");
    std::fs::create_dir_all(&bundled).unwrap();
    let v = |a: Value| {
        std::fs::write(
            bundled.join(format!("{}.json", a["id"].as_str().unwrap())),
            a.to_string(),
        )
        .unwrap()
    };
    let good = safetensors(5);
    v(verified(
        "hf--acme--verified-lora",
        "acme/verified-lora",
        "v.safetensors",
        &sha_of(&good),
        good.len(),
        false,
    ));
    // Pinned to other bytes than Hugging Face now serves.
    let pinned = safetensors(6);
    v(verified(
        "hf--acme--tampered-lora",
        "acme/tampered-lora",
        "t.safetensors",
        &sha_of(&pinned),
        pinned.len(),
        false,
    ));
    let g = safetensors(4);
    v(verified(
        "hf--acme--gated-lora",
        "acme/gated-lora",
        "g.safetensors",
        &sha_of(&g),
        g.len(),
        false,
    ));
    let a = safetensors(8);
    v(verified(
        "hf--acme--adult-verified",
        "acme/adult-verified",
        "a.safetensors",
        &sha_of(&a),
        a.len(),
        true,
    ));
    // One repository, an entry for another model first (by id) and one for this family.
    let (fx, sx) = (safetensors(20), safetensors(21));
    let mut other = verified(
        "hf--acme--multi--a-flux",
        "acme/multi",
        "a-flux.safetensors",
        &sha_of(&fx),
        fx.len(),
        false,
    );
    other["base"] = json!(["black-forest-labs/FLUX.1-dev"]);
    v(other);
    v(verified(
        "hf--acme--multi--b-sdxl",
        "acme/multi",
        "b-sdxl.safetensors",
        &sha_of(&sx),
        sx.len(),
        false,
    ));
    // A union ControlNet: its class and modes are the entry's, whatever its config.json says.
    let w = safetensors(12);
    v(json!({
        "id": "hf--acme--union-cn", "name": "Union CN", "kind": "controlnet", "base": [BASE], "source": "verified",
        "repo": "acme/union-cn", "revision": SHA, "page": "https://huggingface.co/acme/union-cn",
        "files": [{"path": "config.json", "sha256": sha_of(UNION_CONFIG), "bytes": UNION_CONFIG.len()},
                  {"path": "diffusion_pytorch_model.safetensors", "sha256": sha_of(&w), "bytes": w.len()}],
        "class": "ControlNetUnionModel", "modes": ["canny", "depth"],
        "licence": "apache-2.0", "adult": false, "trigger": []
    }));

    let models = Arc::new(
        crate::common::models(
            recipes,
            PathBuf::from("engine"),
            home.path().join("내 OVS 홈"),
            engine.clone(),
            hub.clone(),
            None,
        )
        .with_families_dir(shipped.join("families"))
        .with_addons_dir(bundled),
    );
    // OVS's uv is "already downloaded"; the family's model is installed (its packages without peft).
    let uv = models.paths.uv();
    std::fs::create_dir_all(uv.parent().unwrap()).unwrap();
    std::fs::write(&uv, "").unwrap();
    let py = models.paths.python();
    std::fs::create_dir_all(py.parent().unwrap()).unwrap();
    std::fs::write(&py, "").unwrap();
    let marker = models.paths.marker(FAMILY);
    std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
    std::fs::write(
        &marker,
        json!({"id": FAMILY, "packages": ["diffusers>=0.43"], "files": [], "at": 1}).to_string(),
    )
    .unwrap();
    let secrets = Arc::new(ovs_core::secrets::MemorySecrets::default());
    let core = Core::boot_with(Boot {
        home: Some(home),
        models: Some(models.clone()),
        secrets: Some(secrets.clone()),
        ..Default::default()
    })
    .await;
    Setup {
        core,
        models,
        engine,
        hub,
        secrets,
        shipped,
    }
}

fn connect(s: &Setup) {
    ovs_core::secrets::write_hf(
        &*s.secrets,
        &ovs_core::secrets::HfCredential::pasted("hf_test_token"),
    )
    .unwrap();
}

fn show_adult(s: &Setup) {
    ovs_core::settings::save_settings(
        &s.models.paths.home,
        &ovs_core::settings::Settings {
            show_adult_addons: true,
            ..Default::default()
        },
    )
    .unwrap();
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

async fn install(s: &Setup, body: Value) -> Resp {
    s.core.post("/api/addons/install", body).await
}

/// Installs and waits for the job; the job as it ended.
async fn installed(s: &Setup, body: Value) -> Value {
    let r = install(s, body).await;
    assert_eq!(r.status, 200, "{}", r.text());
    job_done(&s.core, r.json()["id"].as_str().unwrap()).await
}

fn folder(s: &Setup, id: &str) -> PathBuf {
    s.models.paths.addons().join(id)
}

fn record(s: &Setup, id: &str) -> Value {
    serde_json::from_slice(&std::fs::read(folder(s, id).join("addon.json")).unwrap()).unwrap()
}

/// Nothing of `id` is kept: no folder, no partial download.
fn nothing_kept(s: &Setup, id: &str) {
    assert!(!folder(s, id).exists(), "{id} must not be kept");
    let partial = s.models.paths.addons().join(".partial");
    let left: Vec<String> = std::fs::read_dir(&partial)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    assert!(left.is_empty(), "partial downloads left: {left:?}");
    assert!(s.models.addon(id).is_none());
}

fn approvals(s: &Setup) -> Vec<Value> {
    ovs_core::models::store::approvals(&s.models)
        .into_iter()
        .map(|a| serde_json::to_value(a).unwrap())
        .collect()
}

fn files_under(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            if e.path().is_dir() {
                stack.push(e.path());
            } else {
                out.push(
                    e.path()
                        .strip_prefix(dir)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    out.sort();
    out
}

// --- the tests ----------------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn human_installs_hf_lora() {
    let s = setup().await;
    let j = installed(
        &s,
        json!({"repo": "acme/style-lora", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    let id = "hf--acme--style-lora";
    assert_eq!(j["result"]["addon"], id, "{j}");

    // Downloaded: exactly the chosen file, at the pinned commit, into the partial folder.
    let f = s.engine.fetches();
    assert_eq!(f.len(), 1, "{f:?}");
    let one = &f[0]["files"][0];
    assert_eq!(one["repo"], "acme/style-lora");
    assert_eq!(one["revision"], SHA);
    // A public repository: no token goes to the download.
    let envs = s.engine.fetch_envs.lock().unwrap().clone();
    assert!(!envs[0].contains_key("HF_TOKEN"), "{envs:?}");
    assert_eq!(one["allow"], json!(["style.safetensors"]));
    let dir = PathBuf::from(one["dir"].as_str().unwrap());
    assert!(
        dir.ends_with(Path::new(".partial").join(id).join("files")),
        "{dir:?}"
    );

    // Kept: the record, the file (and nothing of huggingface_hub's bookkeeping), the preview picture.
    let r = record(&s, id);
    let bytes = safetensors(1);
    assert_eq!(r["id"], id);
    assert_eq!(r["name"], "style-lora");
    assert_eq!(r["kind"], "lora");
    assert_eq!(r["source"], "huggingface");
    assert_eq!(r["repo"], "acme/style-lora");
    assert_eq!(r["revision"], SHA);
    assert_eq!(r["page"], "https://huggingface.co/acme/style-lora");
    assert_eq!(r["base"], json!([BASE]));
    assert_eq!(
        r["files"],
        json!([{"path": "style.safetensors", "sha256": sha_of(&bytes), "bytes": bytes.len()}])
    );
    assert_eq!(r["weight"], "style.safetensors");
    assert_eq!(r["licence"], "apache-2.0");
    assert_eq!(r["adult"], false);
    assert_eq!(r["trigger"], json!(["acme style"]));
    assert_eq!(r["preview"], "preview.png");
    assert!(r["installedAt"].as_i64().unwrap() > 0);
    assert_eq!(
        files_under(&folder(&s, id)),
        ["addon.json", "files/style.safetensors", "preview.png"]
    );
    assert_eq!(
        std::fs::read(folder(&s, id).join("preview.png")).unwrap(),
        PNG
    );
    nothing_kept_partial(&s);

    let list = s.core.get("/api/addons").await.json();
    let a = list
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == id)
        .expect("listed");
    assert_eq!(a["installed"], true);

    // Asked again: it is there already.
    let again = install(
        &s,
        json!({"repo": "acme/style-lora", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(again.status, 409, "{}", again.text());
    assert_eq!(again.json()["error"]["code"], "AlreadyInstalled");
}

fn nothing_kept_partial(s: &Setup) {
    let partial = s.models.paths.addons().join(".partial");
    let left: Vec<String> = std::fs::read_dir(&partial)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default();
    assert!(left.is_empty(), "partial downloads left: {left:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_verified_installs_without_asking() {
    let s = setup().await;
    let j = installed(
        &s,
        json!({"verified": "hf--acme--verified-lora", "family": FAMILY, "actor": agent()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    assert!(approvals(&s).is_empty());
    let r = record(&s, "hf--acme--verified-lora");
    assert_eq!(r["source"], "verified");
    assert_eq!(r["trigger"], json!(["verified words"]));
    assert_eq!(r["name"], "Verified acme/verified-lora");
    let f = s.engine.fetches();
    assert_eq!(f[0]["files"][0]["allow"], json!(["v.safetensors"]));
    assert_eq!(f[0]["files"][0]["revision"], SHA);

    // The same repository named by an agent is the verified entry: installed already, not asked about.
    let again = install(
        &s,
        json!({"repo": "acme/verified-lora", "family": FAMILY, "actor": agent()}),
    )
    .await;
    assert_eq!(
        again.json()["error"]["code"],
        "AlreadyInstalled",
        "{}",
        again.text()
    );
    assert!(approvals(&s).is_empty());

    // A repository with entries for several models: the one this family takes, installed without asking.
    let j = installed(
        &s,
        json!({"repo": "acme/multi", "family": FAMILY, "actor": agent()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(j["result"]["addon"], "hf--acme--multi--b-sdxl");
    assert!(approvals(&s).is_empty());
    assert_eq!(
        s.engine.fetches()[1]["files"][0]["allow"],
        json!(["b-sdxl.safetensors"])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unverified_one_installs_at_once_when_the_user_lets_agents_install() {
    let s = setup().await;
    let_agents_install(&s.core).await;
    let j = installed(
        &s,
        json!({"repo": "acme/style-lora", "family": FAMILY, "actor": agent()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    assert!(approvals(&s).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_unverified_asks_with_preview_licence_size_page() {
    let s = setup().await;
    let r = install(
        &s,
        json!({"repo": "acme/style-lora", "family": FAMILY, "actor": agent()}),
    )
    .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "NeedsApproval");
    assert!(
        s.engine.fetches().is_empty(),
        "nothing downloads before the yes"
    );

    let list = approvals(&s);
    assert_eq!(list.len(), 1, "{list:?}");
    let a = &list[0];
    assert_eq!(a["kind"], "addon");
    assert_eq!(a["repo"], "acme/style-lora");
    assert_eq!(a["revision"], SHA);
    assert_eq!(a["client"], "claude");
    let ask = &a["addon"];
    assert_eq!(ask["name"], "style-lora");
    assert_eq!(ask["kind"], "lora");
    assert_eq!(ask["licence"], "apache-2.0");
    assert_eq!(ask["label"]["use"], "commercial", "{ask}");
    assert_eq!(ask["bytes"], safetensors(1).len());
    assert_eq!(ask["page"], "https://huggingface.co/acme/style-lora");
    assert_eq!(
        ask["preview"],
        "/api/addons/hf/preview?repo=acme/style-lora"
    );
    assert_eq!(ask["adult"], false);
    assert_eq!(ask["family"], FAMILY);

    // Asking twice keeps one request.
    let _ = install(
        &s,
        json!({"repo": "acme/style-lora", "family": FAMILY, "actor": agent()}),
    )
    .await;
    assert_eq!(approvals(&s).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn gated_or_adult_verified_still_asks() {
    let s = setup().await;
    connect(&s);
    let r = install(
        &s,
        json!({"verified": "hf--acme--gated-lora", "family": FAMILY, "actor": agent()}),
    )
    .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "NeedsApproval");

    show_adult(&s);
    let r = install(
        &s,
        json!({"verified": "hf--acme--adult-verified", "family": FAMILY, "actor": agent()}),
    )
    .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "NeedsApproval");

    let list = approvals(&s);
    assert_eq!(list.len(), 2, "{list:?}");
    let adult = list
        .iter()
        .find(|a| a["repo"] == "acme/adult-verified")
        .unwrap();
    assert_eq!(adult["addon"]["adult"], true);
    let gated = list
        .iter()
        .find(|a| a["repo"] == "acme/gated-lora")
        .unwrap();
    assert_eq!(gated["addon"]["gated"], true);
    assert!(s.engine.fetches().is_empty());

    // The person at the keyboard installs the gated one, with their account's token.
    let j = installed(
        &s,
        json!({"verified": "hf--acme--gated-lora", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    let envs = s.engine.fetch_envs.lock().unwrap().clone();
    assert_eq!(envs.len(), 1, "{envs:?}");
    assert_eq!(
        envs[0].get("HF_TOKEN").map(String::as_str),
        Some("hf_test_token")
    );
    assert_eq!(
        envs[0].get("HF_ENDPOINT").map(String::as_str),
        Some("https://huggingface.co")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn adult_refused_when_setting_off() {
    let s = setup().await;
    for actor in [human(), agent()] {
        let r = install(
            &s,
            json!({"repo": "acme/nsfw-style", "family": FAMILY, "actor": actor}),
        )
        .await;
        assert_eq!(r.status, 403, "{}", r.text());
        assert_eq!(r.json()["error"]["code"], "AdultOff");
        assert_eq!(
            r.json()["error"]["message"],
            "Adult add-ons are off in Settings."
        );
    }
    // The verified list's adult entry too.
    let r = install(
        &s,
        json!({"verified": "hf--acme--adult-verified", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(r.status, 403, "{}", r.text());
    assert!(approvals(&s).is_empty());
    assert!(s.engine.calls().is_empty(), "{:?}", s.engine.calls());
}

#[tokio::test(flavor = "multi_thread")]
async fn verified_hash_mismatch_keeps_nothing() {
    let s = setup().await;
    let j = installed(
        &s,
        json!({"verified": "hf--acme--tampered-lora", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "failed", "{j}");
    assert!(j["error"].as_str().unwrap().contains("SHA-256"), "{j}");
    nothing_kept(&s, "hf--acme--tampered-lora");
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_header_keeps_nothing() {
    let s = setup().await;
    let j = installed(
        &s,
        json!({"repo": "acme/bad-lora", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "failed", "{j}");
    assert!(
        j["error"]
            .as_str()
            .unwrap()
            .contains("not a valid safetensors file"),
        "{j}"
    );
    nothing_kept(&s, "hf--acme--bad-lora");
}

#[tokio::test(flavor = "multi_thread")]
async fn blocked_hash_refused() {
    let s = setup().await;
    let blocked = s.models.paths.registry_addons();
    std::fs::create_dir_all(&blocked).unwrap();
    std::fs::write(
        blocked.join("blocked.json"),
        json!([{"sha256": sha_of(&safetensors(66)).to_uppercase(), "why": "malware"}]).to_string(),
    )
    .unwrap();
    let j = installed(
        &s,
        json!({"repo": "acme/blocked-lora", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "failed", "{j}");
    let msg = j["error"].as_str().unwrap();
    assert!(msg.contains("blocked") && msg.contains("malware"), "{j}");
    nothing_kept(&s, "hf--acme--blocked-lora");
}

#[tokio::test(flavor = "multi_thread")]
async fn never_downloads_pickle_files() {
    let s = setup().await;
    let j = installed(
        &s,
        json!({"repo": "acme/mixed-lora", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    let f = s.engine.fetches();
    assert_eq!(f[0]["files"][0]["allow"], json!(["lora.safetensors"]));
    assert_eq!(
        files_under(&folder(&s, "hf--acme--mixed-lora").join("files")),
        ["lora.safetensors"]
    );

    // A ControlNet: its config and safetensors weight, never the .bin beside it.
    let j = installed(
        &s,
        json!({"repo": "acme/canny-cn", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    let f = s.engine.fetches();
    assert_eq!(
        f[1]["files"][0]["allow"],
        json!(["config.json", "diffusion_pytorch_model.safetensors"])
    );
    let r = record(&s, "hf--acme--canny-cn");
    assert_eq!(r["kind"], "controlnet");
    assert_eq!(r["class"], "ControlNetModel");
    assert!(r.get("weight").is_none(), "{r}");

    // A repository with only pickled weights is refused before anything downloads.
    let r = install(
        &s,
        json!({"repo": "acme/pickle-only", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "AddonRefused");
    assert_eq!(r.json()["error"]["whyCode"], "onlyPickle");
    // Made for another model: refused too.
    let r = install(
        &s,
        json!({"repo": "acme/flux-lora", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["whyCode"], "otherBase");
    // A file name that is not a plain path: refused before anything downloads.
    let r = install(
        &s,
        json!({"repo": "acme/odd-names", "file": "sub\\evil.safetensors", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["whyCode"], "badPath");
    assert_eq!(s.engine.fetches().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn peft_added_once_for_lora() {
    let s = setup().await;
    // A ControlNet needs no peft.
    let j = installed(
        &s,
        json!({"repo": "acme/canny-cn", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    assert!(s.engine.peft_installs().is_empty());
    for repo in ["acme/style-lora", "acme/mixed-lora"] {
        let j = installed(
            &s,
            json!({"repo": repo, "family": FAMILY, "actor": human()}),
        )
        .await;
        assert_eq!(j["state"], "done", "{j}");
    }
    let p = s.engine.peft_installs();
    assert_eq!(p.len(), 1, "{p:?}");
    // The version OVS fixed, and nothing the environment has already.
    assert!(p[0].contains(&"--require-hashes".to_string()), "{p:?}");
    assert!(p[0].iter().any(|a| a.starts_with("peft==")), "{p:?}");
    for there in ["torch", "transformers", "diffusers", "huggingface-hub"] {
        assert!(!p[0].contains(&there.to_string()), "{there}: {p:?}");
    }
    // Recorded with the model's install, so the next LoRA does not ask again.
    let marker: Value =
        serde_json::from_slice(&std::fs::read(s.models.paths.marker(FAMILY)).unwrap()).unwrap();
    assert!(
        marker["packages"]
            .as_array()
            .unwrap()
            .contains(&json!("peft>=0.17")),
        "{marker}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn import_user_lora_with_korean_path() {
    let s = setup().await;
    let dir = s.shipped.join("내 로라 files");
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("수채화 스타일.safetensors");
    let bytes = safetensors(42);
    std::fs::write(&src, &bytes).unwrap();
    let r = s
        .core
        .post(
            "/api/addons/import",
            json!({"path": src.to_string_lossy(), "kind": "lora", "family": FAMILY}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let a = r.json();
    let sha = sha_of(&bytes);
    let id = a["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("file--"), "{id}");
    assert!(id.ends_with(&format!("--{}", &sha[..8])), "{id}");
    assert_eq!(a["name"], "수채화 스타일");
    assert_eq!(a["source"], "file");
    assert_eq!(a["kind"], "lora");
    assert_eq!(a["licence"], "unknown");
    assert_eq!(a["base"], json!([BASE]));
    assert_eq!(a["files"][0]["sha256"], sha);
    let weight = a["weight"].as_str().unwrap();
    assert_eq!(
        std::fs::read(folder(&s, &id).join("files").join(weight)).unwrap(),
        bytes
    );
    assert!(src.is_file(), "the original stays where it was");
    assert_eq!(record(&s, &id), a);
    assert!(s.models.addon(&id).is_some());
    nothing_kept_partial(&s);

    // With a licence given.
    let src2 = dir.join("other.safetensors");
    std::fs::write(&src2, safetensors(43)).unwrap();
    let r = s
        .core
        .post(
            "/api/addons/import",
            json!({"path": src2.to_string_lossy(), "kind": "lora", "family": FAMILY, "licence": "cc-by-4.0"}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["licence"], "cc-by-4.0");
}

#[tokio::test(flavor = "multi_thread")]
async fn import_refuses_ckpt_and_controlnet_file() {
    let s = setup().await;
    let dir = s.shipped.join("mine");
    std::fs::create_dir_all(&dir).unwrap();
    let ckpt = dir.join("style.ckpt");
    std::fs::write(&ckpt, b"PICKLE").unwrap();
    let r = s
        .core
        .post(
            "/api/addons/import",
            json!({"path": ckpt.to_string_lossy(), "kind": "lora", "family": FAMILY}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "OnlySafetensors");

    let cn = dir.join("cn.safetensors");
    std::fs::write(&cn, safetensors(11)).unwrap();
    let r = s
        .core
        .post(
            "/api/addons/import",
            json!({"path": cn.to_string_lossy(), "kind": "controlnet", "family": FAMILY}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(
        r.json()["error"]["message"],
        "From a file, only LoRAs for now."
    );

    // A file that says .safetensors but is not one.
    let fake = dir.join("fake.safetensors");
    std::fs::write(&fake, b"\x08\0\0\0\0\0\0\0not json").unwrap();
    let r = s
        .core
        .post(
            "/api/addons/import",
            json!({"path": fake.to_string_lossy(), "kind": "lora", "family": FAMILY}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(
        r.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not a valid safetensors file")
    );
    assert!(s.models.installed_addons().is_empty());
    nothing_kept_partial(&s);
}

#[tokio::test(flavor = "multi_thread")]
async fn remove_deletes_folder() {
    let s = setup().await;
    let j = installed(
        &s,
        json!({"repo": "acme/style-lora", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    let id = "hf--acme--style-lora";
    assert!(folder(&s, id).is_dir());
    let r = s
        .core
        .api("DELETE", &format!("/api/addons/{id}"), None)
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(!folder(&s, id).exists());
    assert!(s.models.addon(id).is_none());
    nothing_kept_partial(&s);
    let r = s
        .core
        .api("DELETE", &format!("/api/addons/{id}"), None)
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
    // Never a path.
    for bad in ["..", ".partial", "a/b", "a\\b", "c:x"] {
        let e = ovs_core::models::addon_install::remove_addon(&s.models, bad).unwrap_err();
        assert_eq!(e.status.as_u16(), 400, "{bad}");
    }
    assert!(s.models.paths.addons().is_dir());
}

#[tokio::test(flavor = "multi_thread")]
async fn approval_approved_runs_install() {
    let s = setup().await;
    let r = install(
        &s,
        json!({"repo": "acme/style-lora", "family": FAMILY, "actor": agent()}),
    )
    .await;
    assert_eq!(r.json()["error"]["code"], "NeedsApproval", "{}", r.text());
    let id = approvals(&s)[0]["id"].as_str().unwrap().to_string();
    let r = s
        .core
        .post(
            &format!("/api/models/approvals/{id}"),
            json!({ "approve": true }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = job_done(&s.core, r.json()["id"].as_str().unwrap()).await;
    assert_eq!(j["state"], "done", "{j}");
    assert!(approvals(&s).is_empty());
    assert_eq!(record(&s, "hf--acme--style-lora")["source"], "huggingface");

    // Declined: nothing installs.
    let r = install(
        &s,
        json!({"repo": "acme/mixed-lora", "family": FAMILY, "actor": agent()}),
    )
    .await;
    assert_eq!(r.json()["error"]["code"], "NeedsApproval");
    let id = approvals(&s)[0]["id"].as_str().unwrap().to_string();
    let r = s
        .core
        .post(
            &format!("/api/models/approvals/{id}"),
            json!({ "approve": false }),
        )
        .await;
    assert_eq!(r.json()["declined"], true);
    assert!(s.models.addon("hf--acme--mixed-lora").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn import_and_remove_are_the_users() {
    let s = setup().await;
    let dir = s.shipped.join("mine");
    std::fs::create_dir_all(&dir).unwrap();
    let src = dir.join("style.safetensors");
    std::fs::write(&src, safetensors(30)).unwrap();
    let r = s
        .core
        .post(
            "/api/addons/import",
            json!({"path": src.to_string_lossy(), "kind": "lora", "family": FAMILY, "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 403, "{}", r.text());
    assert!(
        !s.models.paths.addons().exists(),
        "nothing is created for an agent"
    );

    // The user imports it; an agent may not remove it.
    let r = s
        .core
        .post(
            "/api/addons/import",
            json!({"path": src.to_string_lossy(), "kind": "lora", "family": FAMILY, "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    let r = s
        .core
        .api(
            "DELETE",
            &format!("/api/addons/{id}"),
            Some(json!({"actor": agent()})),
        )
        .await;
    assert_eq!(r.status, 403, "{}", r.text());
    assert!(s.models.addon(&id).is_some());
    let r = s
        .core
        .api(
            "DELETE",
            &format!("/api/addons/{id}"),
            Some(json!({"actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(s.models.addon(&id).is_none());
}

async fn yes(s: &Setup) -> Resp {
    let id = approvals(s)[0]["id"].as_str().unwrap().to_string();
    s.core
        .post(
            &format!("/api/models/approvals/{id}"),
            json!({ "approve": true }),
        )
        .await
}

/// The yes is for what the user was shown: a new commit, or other files at it, and nothing installs.
#[tokio::test(flavor = "multi_thread")]
async fn approval_refused_when_the_repository_changed() {
    let s = setup().await;
    // A new commit.
    let r = install(
        &s,
        json!({"repo": "acme/style-lora", "family": FAMILY, "actor": agent()}),
    )
    .await;
    assert_eq!(r.json()["error"]["code"], "NeedsApproval");
    s.hub.change(
        "acme/style-lora",
        "fedcba9876543210fedcba9876543210fedcba98",
        None,
    );
    let r = yes(&s).await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "ModelChanged");

    // Other files at the same commit (a bigger weight).
    let r = install(
        &s,
        json!({"repo": "acme/mixed-lora", "family": FAMILY, "actor": agent()}),
    )
    .await;
    assert_eq!(r.json()["error"]["code"], "NeedsApproval");
    let mut bigger = safetensors(2);
    bigger.extend_from_slice(b"    ");
    s.hub.change(
        "acme/mixed-lora",
        SHA,
        Some(vec![("lora.safetensors", bigger)]),
    );
    let r = yes(&s).await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "ModelChanged");
    assert!(s.engine.fetches().is_empty(), "nothing downloads");
    assert!(s.models.installed_addons().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_preview_is_served_for_an_installed_addon() {
    let s = setup().await;
    let j = installed(
        &s,
        json!({"repo": "acme/style-lora", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    let id = "hf--acme--style-lora";
    let r = s.core.get(&format!("/api/addons/{id}/preview")).await;
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-type").as_deref(), Some("image/png"));
    assert_eq!(
        r.header("x-content-type-options").as_deref(),
        Some("nosniff")
    );
    assert_eq!(r.body, PNG);
    // The picture is behind the API token like every route.
    let anon = s
        .core
        .raw("GET", &format!("/api/addons/{id}/preview"), &[], None)
        .await;
    assert_eq!(anon.status, 401);

    // No picture saved, not installed, or not an id: 404.
    std::fs::remove_file(folder(&s, id).join("preview.png")).unwrap();
    assert_eq!(
        s.core
            .get(&format!("/api/addons/{id}/preview"))
            .await
            .status,
        404
    );
    assert_eq!(
        s.core
            .get("/api/addons/hf--nobody--none/preview")
            .await
            .status,
        404
    );
    assert_eq!(s.core.get("/api/addons/..%2Fx/preview").await.status, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_preview_of_an_adult_addon_needs_the_setting() {
    let s = setup().await;
    show_adult(&s);
    let j = installed(
        &s,
        json!({"verified": "hf--acme--adult-verified", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    let path = "/api/addons/hf--acme--adult-verified/preview";
    // Shown: not refused (this entry has no picture saved).
    assert_ne!(s.core.get(path).await.status, 403);
    ovs_core::settings::save_settings(&s.models.paths.home, &Default::default()).unwrap();
    assert_eq!(s.core.get(path).await.status, 403);
}

/// L1: a verified ControlNet keeps the class and modes its entry gives, even when the repository's config.json names
/// another class (xinsir's union ControlNet says `ControlNetModel`).
#[tokio::test(flavor = "multi_thread")]
async fn verified_controlnet_keeps_its_class_and_modes() {
    let s = setup().await;
    let j = installed(
        &s,
        json!({"verified": "hf--acme--union-cn", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    let r = record(&s, "hf--acme--union-cn");
    assert_eq!(r["class"], "ControlNetUnionModel", "{r}");
    assert_eq!(r["modes"], json!(["canny", "depth"]), "{r}");
    // An unverified ControlNet still takes its class from its config.
    let j = installed(
        &s,
        json!({"repo": "acme/canny-cn", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(record(&s, "hf--acme--canny-cn")["class"], "ControlNetModel");
}

/// M2: a ControlNet the family's pipeline cannot pair with is refused before anything downloads.
#[tokio::test(flavor = "multi_thread")]
async fn unpaired_controlnet_refused_before_download() {
    let s = setup().await;
    let r = install(
        &s,
        json!({"repo": "acme/flux-cn", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "AddonRefused");
    assert_eq!(r.json()["error"]["whyCode"], "controlnetUnpaired");
    assert!(
        r.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("FluxControlNetModel"),
        "{}",
        r.text()
    );
    assert!(s.engine.fetches().is_empty());
    nothing_kept(&s, "hf--acme--flux-cn");
}

/// M8: IP-Adapter files in a repository OVS has not verified are refused (they would install as a LoRA that never
/// fits); IP-Adapters come from the verified list.
#[tokio::test(flavor = "multi_thread")]
async fn ip_adapter_from_an_unverified_repo_refused() {
    let s = setup().await;
    for body in [
        json!({"repo": "acme/ip-adapter", "file": "ip-adapter_sd15.safetensors", "family": FAMILY, "actor": human()}),
        json!({"repo": "acme/ip-adapter", "family": FAMILY, "actor": human()}),
    ] {
        let r = install(&s, body.clone()).await;
        assert_eq!(r.status, 409, "{body}: {}", r.text());
        assert_eq!(
            r.json()["error"]["whyCode"],
            "ipadapterNotVerified",
            "{body}"
        );
    }
    assert!(s.engine.fetches().is_empty());
    assert!(s.models.installed_addons().is_empty());
}

/// L3: with adult add-ons off, a file whose name is explicit is never offered or installed from a collection that is
/// not flagged adult, and a repository whose every file is explicit is adult; with them on, it installs as adult.
#[tokio::test(flavor = "multi_thread")]
async fn adult_file_names_follow_the_setting() {
    let s = setup().await;
    let r = install(
        &s,
        json!({"repo": "acme/collection", "file": "poses/NSFW-pose.safetensors", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(r.status, 403, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "AdultOff");
    // Asked without a file: only the plain one is a choice, so it is the one.
    let j = installed(
        &s,
        json!({"repo": "acme/collection", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    assert_eq!(
        s.engine.fetches()[0]["files"][0]["allow"],
        json!(["calm-style.safetensors"])
    );
    let r = install(
        &s,
        json!({"repo": "acme/all-spicy", "file": "nude-a.safetensors", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(r.status, 403, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "AdultOff");
    assert_eq!(s.engine.fetches().len(), 1);

    show_adult(&s);
    let j = installed(
        &s,
        json!({"repo": "acme/collection", "file": "poses/NSFW-pose.safetensors", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    let id = j["result"]["addon"].as_str().unwrap().to_string();
    assert_eq!(id, "hf--acme--collection--nsfw-pose");
    assert_eq!(record(&s, &id)["adult"], true);
}

/// M1: a family the user's agent made takes no add-ons: an install for it is refused with its own code.
#[tokio::test(flavor = "multi_thread")]
async fn agent_family_takes_no_addon_installs() {
    let s = setup().await;
    let id = "agent-sdxl";
    let fam = s.shipped.join("families").join(id);
    std::fs::create_dir_all(&fam).unwrap();
    let mut f: Value = serde_json::from_slice(
        &std::fs::read(s.shipped.join("families").join(FAMILY).join("family.json")).unwrap(),
    )
    .unwrap();
    f["id"] = json!(id);
    std::fs::write(fam.join("family.json"), f.to_string()).unwrap();
    let rd = s.shipped.join("recipes").join(id);
    std::fs::create_dir_all(&rd).unwrap();
    let mut r: Value = serde_json::from_slice(
        &std::fs::read(s.shipped.join("recipes").join(FAMILY).join("recipe.json")).unwrap(),
    )
    .unwrap();
    r["id"] = json!(id);
    r["family"] = json!(id);
    r["source"] = json!("agent");
    std::fs::write(rd.join("recipe.json"), r.to_string()).unwrap();
    std::fs::write(
        s.models.paths.marker(id),
        json!({"id": id, "packages": [], "files": [], "at": 1}).to_string(),
    )
    .unwrap();
    for body in [
        json!({"verified": "hf--acme--verified-lora", "family": id, "actor": human()}),
        json!({"repo": "acme/style-lora", "family": id, "actor": human()}),
    ] {
        let r = install(&s, body.clone()).await;
        assert_eq!(r.status, 409, "{body}: {}", r.text());
        assert_eq!(r.json()["error"]["whyCode"], "agentFamily", "{body}");
    }
    assert!(s.engine.fetches().is_empty());
}

/// A collection's card and its install agree on the add-on's id, and one file has one id whatever the adult setting
/// (the id counts every weight of the repository, adult-named ones too; only what is offered is filtered): once it is
/// installed the card says so, under the same id, with the setting off and on.
#[tokio::test(flavor = "multi_thread")]
async fn a_collection_card_shows_installed_after_its_install() {
    let id = "hf--acme--collection--calm-style";
    for adult_shown in [false, true] {
        let s = setup().await;
        if adult_shown {
            show_adult(&s);
        }
        let card = |cards: Value| {
            cards["cards"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["repo"] == "acme/collection")
                .cloned()
                .unwrap_or_else(|| panic!("the collection's card: {cards}"))
        };
        let path = format!("/api/addons/hf?family={FAMILY}&kind=lora");
        let before = card(s.core.get(&path).await.json());
        assert_eq!(before["installed"], false, "{adult_shown}: {before}");
        assert_eq!(
            before["files"],
            json!(["calm-style.safetensors"]),
            "{adult_shown}: {before}"
        );
        assert_eq!(before["id"], id, "{adult_shown}: {before}");
        let j = installed(
            &s,
            json!({"repo": "acme/collection", "family": FAMILY, "actor": human()}),
        )
        .await;
        assert_eq!(j["state"], "done", "{adult_shown}: {j}");
        assert_eq!(j["result"]["addon"], id, "{adult_shown}: {j}");
        let after = card(s.core.get(&path).await.json());
        assert_eq!(after["id"], id, "{adult_shown}: {after}");
        assert_eq!(after["installed"], true, "{adult_shown}: {after}");
    }
}

/// Leftovers in `<home>/addons/.partial` (a download, an import or a removal the app did not finish) are cleared when
/// the core starts and no other core runs on the same home; with another core running they stay (it may be using
/// them).
#[tokio::test(flavor = "multi_thread")]
async fn leftover_partial_folders_go_at_start() {
    let leftovers = |m: &Models| {
        let partial = m.paths.addons().join(".partial");
        for (dir, file) in [
            ("hf--acme--style-lora/files", "style.safetensors"),
            ("import-0123", "x.safetensors"),
            (".removing-4567/files", "y.safetensors"),
        ] {
            std::fs::create_dir_all(partial.join(dir)).unwrap();
            std::fs::write(partial.join(dir).join(file), b"left").unwrap();
        }
        std::fs::write(partial.join("stray.tmp"), b"left").unwrap();
    };
    let left = |m: &Models| -> Vec<String> {
        std::fs::read_dir(m.paths.addons().join(".partial"))
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .collect()
            })
            .unwrap_or_default()
    };
    let new_models = |home: &Path| {
        Arc::new(crate::common::models(
            home.join("recipes"),
            PathBuf::from("engine"),
            home.join("내 OVS 홈"),
            ovs_core::process::real_spawner(),
            Hub::new(),
            None,
        ))
    };
    let home = Tmp::new("ovs-addon-leftovers-");
    let path = home.path().to_path_buf();
    let m = new_models(&path);
    leftovers(&m);
    // An installed add-on beside them stays.
    std::fs::create_dir_all(m.paths.addons().join("kept")).unwrap();
    let mut core = Core::boot_with(Boot {
        home: Some(home),
        models: Some(m.clone()),
        ..Default::default()
    })
    .await;
    assert!(left(&m).is_empty(), "left: {:?}", left(&m));
    assert!(m.paths.addons().join("kept").is_dir());

    // Another core on the same home while this one runs: nothing of this one's is touched.
    leftovers(&m);
    let second = ovs_core::start_core(ovs_core::CoreOpts {
        port: Some(0),
        ovs_home: Some(path.clone()),
        models: Some(m.clone()),
        secrets: Some(Arc::new(ovs_core::secrets::MemorySecrets::default())),
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(left(&m).len(), 4, "{:?}", left(&m));
    second.shutdown().await.unwrap();
    core.close().await;
}

/// The saved preview is read only when it is a plain file: a link in its place (to anything) is not followed.
#[tokio::test(flavor = "multi_thread")]
async fn saved_preview_never_follows_a_link() {
    let s = setup().await;
    let j = installed(
        &s,
        json!({"repo": "acme/style-lora", "family": FAMILY, "actor": human()}),
    )
    .await;
    assert_eq!(j["state"], "done", "{j}");
    let id = "hf--acme--style-lora";
    let preview = folder(&s, id).join("preview.png");
    let secret = s.shipped.join("secret.png");
    std::fs::write(&secret, PNG).unwrap();
    std::fs::remove_file(&preview).unwrap();
    #[cfg(unix)]
    let linked = std::os::unix::fs::symlink(&secret, &preview);
    #[cfg(windows)]
    let linked = std::os::windows::fs::symlink_file(&secret, &preview);
    if let Err(e) = linked {
        // Windows without Developer Mode or the privilege cannot make one: the check stays, untested here.
        eprintln!("skipped: cannot make a link here ({e})");
        return;
    }
    let r = s.core.get(&format!("/api/addons/{id}/preview")).await;
    assert_eq!(r.status, 404, "{}", r.text());
}

/// M2: when `<home>/addons/.partial` is itself a link (or a Windows junction), the start-up sweep removes only the link
/// and never what it points to.
#[test]
fn the_sweep_never_follows_a_linked_partial_folder() {
    let tmp = Tmp::new("ovs-addon-sweep-link-");
    let m = crate::common::models(
        tmp.path().join("recipes"),
        PathBuf::from("engine"),
        tmp.path().join("home"),
        ovs_core::process::real_spawner(),
        Hub::new(),
        None,
    );
    let elsewhere = tmp.path().join("elsewhere");
    std::fs::create_dir_all(elsewhere.join("sub")).unwrap();
    std::fs::write(elsewhere.join("keep.txt"), b"keep").unwrap();
    std::fs::write(elsewhere.join("sub").join("keep2.txt"), b"keep").unwrap();
    std::fs::create_dir_all(m.paths.addons()).unwrap();
    let link = m.paths.addons().join(".partial");
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(&elsewhere, &link).is_ok();
    #[cfg(windows)]
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&elsewhere)
        .output()
        .is_ok_and(|o| o.status.success());
    if !made {
        eprintln!("skipped: cannot make a link or junction here");
        return;
    }
    ovs_core::models::addon_install::clear_leftovers(&m);
    assert!(elsewhere.join("keep.txt").is_file());
    assert!(elsewhere.join("sub").join("keep2.txt").is_file());
    assert!(
        std::fs::symlink_metadata(&link).is_err(),
        "the link itself goes"
    );
}
