//! Inspecting a Hugging Face repository for this PC (stage 2b, Decision 5): from metadata only, how it connects (Ready
//! to install / Needs the agent / Can't run here), its versions (the denoiser's precisions) each with the stage-1
//! verdict and whole download, and the one this PC would take.
use crate::common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use common::{Boot, Core, Tmp, enc};
use ovs_core::models::Models;
use ovs_core::models::sysinfo::SystemInfo;
use ovs_core::models::variants::Quality;
use serde_json::{Value, json};

const FLUX: &str = "black-forest-labs/FLUX.1-dev";
const GGUF: &str = "city96/FLUX.1-dev-gguf";

fn sha_of(id: &str) -> String {
    use sha2::Digest;
    let h = sha2::Sha256::digest(id.as_bytes());
    h.iter().map(|b| format!("{b:02x}")).collect::<String>()[..40].to_string()
}

/// Hugging Face as canned JSON: the first key found in the URL answers (`None`: a failed request). URLs whose key is
/// in `private` answer 401 without a token, as a gated repository's files do. Every request is kept.
struct Hub {
    answers: Vec<(String, Option<Value>)>,
    private: Vec<String>,
    asked: Mutex<Vec<String>>,
    with_token: Mutex<Vec<(String, String)>>,
    /// Files served by byte range (a safetensors file's header): the first key found in the URL answers.
    files: Vec<(String, Vec<u8>)>,
}

impl Hub {
    fn new(answers: Vec<(String, Option<Value>)>) -> Arc<Hub> {
        Arc::new(Hub {
            answers,
            private: vec![],
            asked: Mutex::new(vec![]),
            with_token: Mutex::new(vec![]),
            files: vec![],
        })
    }
    fn answer(&self, url: &str) -> std::io::Result<Vec<u8>> {
        for (k, v) in &self.answers {
            if url.contains(k.as_str()) {
                return v
                    .as_ref()
                    .map(|v| serde_json::to_vec(v).unwrap())
                    .ok_or_else(|| std::io::Error::other("503"));
            }
        }
        Err(std::io::Error::other(format!("no canned answer for {url}")))
    }
    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl ovs_core::agent_install::Fetch for Hub {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        self.asked.lock().unwrap().push(url.to_string());
        if self.private.iter().any(|k| url.contains(k.as_str())) {
            return Err(std::io::Error::other("401 Unauthorized"));
        }
        self.answer(url)
    }
    fn get_bearer(&self, url: &str, token: &str) -> std::io::Result<Vec<u8>> {
        self.asked.lock().unwrap().push(url.to_string());
        self.with_token
            .lock()
            .unwrap()
            .push((url.to_string(), token.to_string()));
        self.answer(url)
    }
    fn get_range(
        &self,
        url: &str,
        _token: Option<&str>,
        start: u64,
        end: u64,
    ) -> std::io::Result<Vec<u8>> {
        self.asked
            .lock()
            .unwrap()
            .push(format!("{url} bytes={start}-{end}"));
        let (_, bytes) = self
            .files
            .iter()
            .find(|(k, _)| url.contains(k.as_str()))
            .ok_or_else(|| std::io::Error::other(format!("404 no file {url}")))?;
        let end = (end as usize).min(bytes.len() - 1);
        Ok(bytes[start as usize..=end].to_vec())
    }
    fn head_bearer(&self, url: &str, token: &str) -> std::io::Result<u16> {
        self.with_token
            .lock()
            .unwrap()
            .push((url.to_string(), token.to_string()));
        Ok(302)
    }
}

fn flux_index() -> Value {
    json!({
        "_class_name": "FluxPipeline",
        "_diffusers_version": "0.30.0.dev0",
        "scheduler": ["diffusers", "FlowMatchEulerDiscreteScheduler"],
        "text_encoder": ["transformers", "CLIPTextModel"],
        "text_encoder_2": ["transformers", "T5EncoderModel"],
        "tokenizer": ["transformers", "CLIPTokenizer"],
        "tokenizer_2": ["transformers", "T5TokenizerFast"],
        "transformer": ["diffusers", "FluxTransformer2DModel"],
        "vae": ["diffusers", "AutoencoderKL"]
    })
}

const FLUX_FILES: &[(&str, u64)] = &[
    (".gitattributes", 1_500),
    ("README.md", 10_000),
    ("LICENSE.md", 20_000),
    ("ae.safetensors", 335_000_000),
    ("flux1-dev.safetensors", 23_800_000_000),
    ("model_index.json", 536),
    ("scheduler/scheduler_config.json", 273),
    ("text_encoder/config.json", 613),
    ("text_encoder/model.safetensors", 246_144_152),
    ("text_encoder_2/config.json", 782),
    (
        "text_encoder_2/model-00001-of-00002.safetensors",
        4_994_582_224,
    ),
    (
        "text_encoder_2/model-00002-of-00002.safetensors",
        4_530_066_360,
    ),
    ("text_encoder_2/model.safetensors.index.json", 19_885),
    ("tokenizer/merges.txt", 524_619),
    ("tokenizer/special_tokens_map.json", 588),
    ("tokenizer/tokenizer_config.json", 705),
    ("tokenizer/vocab.json", 1_059_962),
    ("tokenizer_2/special_tokens_map.json", 2_543),
    ("tokenizer_2/spiece.model", 791_656),
    ("tokenizer_2/tokenizer.json", 2_424_035),
    ("tokenizer_2/tokenizer_config.json", 20_817),
    ("transformer/config.json", 378),
    (
        "transformer/diffusion_pytorch_model-00001-of-00003.safetensors",
        9_962_580_296,
    ),
    (
        "transformer/diffusion_pytorch_model-00002-of-00003.safetensors",
        9_949_328_904,
    ),
    (
        "transformer/diffusion_pytorch_model-00003-of-00003.safetensors",
        3_870_584_832,
    ),
    (
        "transformer/diffusion_pytorch_model.safetensors.index.json",
        121_262,
    ),
    ("vae/config.json", 820),
    ("vae/diffusion_pytorch_model.safetensors", 167_666_902),
];

const Q8_BYTES: u64 = 12_700_000_000;
const Q4_BYTES: u64 = 6_930_000_000;

fn repo_json(
    id: &str,
    tag: Option<&str>,
    gated: Value,
    base: &[&str],
    tags: &[&str],
    files: &[(&str, u64)],
) -> Value {
    json!({"id": id, "sha": sha_of(id), "pipeline_tag": tag, "library_name": "diffusers", "gated": gated,
        "downloads": 1000, "tags": tags, "cardData": {"license": "other", "base_model": base},
        "siblings": files.iter().map(|(f, s)| json!({"rfilename": f, "size": s})).collect::<Vec<_>>()})
}

fn gguf_files() -> Vec<(&'static str, u64)> {
    vec![
        ("README.md", 2_000),
        ("flux1-dev-BF16.gguf", 23_800_000_000),
        ("flux1-dev-Q4_K_M.gguf", Q4_BYTES),
        ("flux1-dev-Q8_0.gguf", Q8_BYTES),
        ("flux1-dev-IQ2_XS.gguf", 3_000_000_000),
    ]
}

fn index_key(repo: &str) -> String {
    format!("resolve/{}/model_index.json", sha_of(repo))
}

/// As Hugging Face's query parts are written: everything but letters, digits and `-_.` encoded.
fn quant_key(repo: &str) -> String {
    const PART: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.');
    let q = format!("base_model:quantized:{repo}");
    format!("filter={}", percent_encoding::utf8_percent_encode(&q, PART))
}

/// FLUX.1-dev as a standard diffusers repository (`gated` as Hugging Face says it), with city96's GGUFs found as
/// its quantized versions; an FP8 repository among the hits has no GGUF and is not read for files.
fn flux_hub(gated: Value) -> Vec<(String, Option<Value>)> {
    let gguf = repo_json(
        GGUF,
        Some("text-to-image"),
        json!(false),
        &[FLUX],
        &["gguf"],
        &gguf_files(),
    );
    let fp8 = repo_json(
        "someone/FLUX.1-dev-fp8",
        Some("text-to-image"),
        json!(false),
        &[FLUX],
        &["diffusers"],
        &[("flux1-dev-fp8.safetensors", 11_900_000_000)],
    );
    vec![
        (index_key(FLUX), Some(flux_index())),
        (quant_key(FLUX), Some(json!([gguf.clone(), fp8]))),
        (format!("api/models/{GGUF}"), Some(gguf)),
        (
            format!("api/models/{FLUX}"),
            Some(repo_json(
                FLUX,
                Some("text-to-image"),
                gated,
                &[],
                &["diffusers"],
                FLUX_FILES,
            )),
        ),
    ]
}

fn system(vram: f64, ram: f64) -> SystemInfo {
    SystemInfo {
        os: crate::common::nvidia_pc().os.to_string(),
        gpu: ovs_core::models::gpu::Gpu {
            vendor: "nvidia".into(),
            name: "Test GPU".into(),
            vram_gb: vram,
        },
        ram_gb: ram,
        free_disk_gb: 500.0,
    }
}

struct Setup {
    core: Core,
    models: Arc<Models>,
    secrets: Arc<ovs_core::secrets::MemorySecrets>,
    _recipes: Tmp,
}

async fn setup(hub: Arc<Hub>, sys: SystemInfo) -> Setup {
    let recipes = Tmp::new("ovs-recipes-");
    let home = Tmp::new("ovs-home-");
    let models = Arc::new(crate::common::models(
        recipes.path().to_path_buf(),
        PathBuf::from("engine"),
        home.path().to_path_buf(),
        common::FakeSpawner::new(),
        hub.clone(),
        None,
    ));
    models.set_system_for_tests(Some(sys));
    let secrets = Arc::new(ovs_core::secrets::MemorySecrets::default());
    let core = Core::boot_with(Boot {
        home: Some(home),
        models: Some(models.clone()),
        secrets: Some(secrets.clone()),
        // The account routes ask the same Hugging Face (whoami).
        fetch: Some(hub),
        ..Default::default()
    })
    .await;
    Setup {
        core,
        models,
        secrets,
        _recipes: recipes,
    }
}

async fn inspect(s: &Setup, repo: &str) -> common::Resp {
    s.core
        .api(
            "GET",
            &format!("/api/models/hf/inspect?repo={}", enc(repo)),
            None,
        )
        .await
}

fn set_quality(s: &Setup, q: Quality) {
    ovs_core::settings::save_settings(
        &s.models.paths.home,
        &ovs_core::settings::Settings {
            model_quality: q,
            ..Default::default()
        },
    )
    .unwrap();
}

fn version<'a>(v: &'a Value, id: &str) -> &'a Value {
    v["versions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == id)
        .unwrap_or_else(|| panic!("no version {id} in {v}"))
}

fn gb(bytes: u64) -> f64 {
    (bytes as f64 / 1e9 * 100.0).round() / 100.0
}

#[tokio::test(flavor = "multi_thread")]
async fn a_standard_repo_is_ready_with_its_versions() {
    // A 16 GB card in a PC with 96 GB of RAM: models may use half of it, and BF16 has 33.6 GB wait there.
    let s = setup(Hub::new(flux_hub(json!(false))), system(16.0, 96.0)).await;
    let r = inspect(&s, FLUX).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let v = r.json();
    assert_eq!(v["repo"], FLUX);
    assert_eq!(v["connect"], "ready");
    assert!(v["why"].is_null(), "{v}");
    assert_eq!(v["task"], "image");
    assert_eq!(v["license"], "other");
    assert!(v["commercial"].is_null());
    // The label from the one licence table (I2): `other` with no name OVS knows is "check".
    assert_eq!(v["label"], json!({"use": "check", "credit": false}), "{v}");
    assert_eq!(v["gated"], false);
    let ids: Vec<&str> = v["versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["bf16", "fp8", "q8", "q4"]);
    let labels: Vec<&str> = v["versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["BF16", "FP8", "GGUF Q8", "GGUF Q4"]);
    assert_eq!(version(&v, "q8")["precision"], "q8");
    // As it is, the transformer does not fit the card: part waits in RAM, slow. In FP8 it runs on the GPU.
    assert_eq!(version(&v, "bf16")["verdict"]["status"], "slow");
    assert_eq!(version(&v, "fp8")["verdict"]["status"], "installable");
    assert_eq!(version(&v, "q4")["verdict"]["status"], "installable");
    assert!(
        version(&v, "fp8")["vramGb"].as_f64().unwrap()
            < version(&v, "bf16")["vramGb"].as_f64().unwrap()
    );
    assert_eq!(
        version(&v, "fp8")["verdict"]["reasons"]["gpu"]["needGb"],
        version(&v, "fp8")["vramGb"]
    );
    assert_eq!(v["best"], "fp8");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_8gb_card_gets_the_gguf() {
    let s = setup(Hub::new(flux_hub(json!(false))), system(8.0, 64.0)).await;
    // Balanced (the default): the smallest version, a GGUF, is what fits best.
    let v = inspect(&s, FLUX).await.json();
    assert_eq!(v["best"], "q4", "{v}");
    assert_eq!(version(&v, "bf16")["verdict"]["status"], "tooBig");
    assert_eq!(version(&v, "q4")["verdict"]["status"], "slow");
    set_quality(&s, Quality::Fastest);
    assert_eq!(inspect(&s, FLUX).await.json()["best"], "q4");
    // Best keeps to Q8 and above; of those FP8 needs the least (half the BF16 weights, less than the Q8 file), so
    // the stage-1 rule takes it, offloaded.
    set_quality(&s, Quality::Best);
    assert_eq!(inspect(&s, FLUX).await.json()["best"], "fp8");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_versions_size_is_the_whole_download() {
    let s = setup(Hub::new(flux_hub(json!(false))), system(16.0, 32.0)).await;
    let v = inspect(&s, FLUX).await.json();
    // Everything a version downloads: model_index.json, every component's configs and tokenizers, the text encoders
    // and the VAE, and the transformer in that version. Not the single-file checkpoints at the top of the repo.
    let all: u64 = FLUX_FILES
        .iter()
        .filter(|(f, _)| f.contains('/') || *f == "model_index.json")
        .map(|(_, s)| *s)
        .sum();
    let transformer_weights: u64 = FLUX_FILES
        .iter()
        .filter(|(f, _)| f.starts_with("transformer/") && f.ends_with(".safetensors"))
        .map(|(_, s)| *s)
        .sum();
    assert_eq!(version(&v, "bf16")["sizeGb"], json!(gb(all)));
    assert_eq!(version(&v, "fp8")["sizeGb"], json!(gb(all)));
    assert_eq!(
        version(&v, "q8")["sizeGb"],
        json!(gb(all - transformer_weights + Q8_BYTES))
    );
    assert_eq!(
        version(&v, "q4")["sizeGb"],
        json!(gb(all - transformer_weights + Q4_BYTES))
    );
    // The verdict's disk check is about the same download (plus the Python environment on a first install).
    let d = &version(&v, "q4")["verdict"]["reasons"]["disk"];
    assert_eq!(
        d["needGb"].as_f64().unwrap() - d["envGb"].as_f64().unwrap(),
        gb(all - transformer_weights + Q4_BYTES)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn odd_repo_says_needs_the_agent_with_why() {
    let custom = "someone/custom-pipe";
    let unknown = "someone/new-pipe";
    let files: &[(&str, u64)] = &[
        ("model_index.json", 300),
        ("transformer/config.json", 300),
        (
            "transformer/diffusion_pytorch_model.safetensors",
            5_000_000_000,
        ),
    ];
    let hub = Hub::new(vec![
        (
            index_key(custom),
            Some(
                json!({"_class_name": ["pipeline.py", "MyPipeline"], "transformer": ["diffusers", "X"]}),
            ),
        ),
        (
            index_key(unknown),
            Some(json!({"_class_name": "BrandNewPipeline", "transformer": ["diffusers", "X"]})),
        ),
        (
            format!("api/models/{custom}"),
            Some(repo_json(
                custom,
                Some("text-to-image"),
                json!(false),
                &[],
                &[],
                files,
            )),
        ),
        (
            format!("api/models/{unknown}"),
            Some(repo_json(
                unknown,
                Some("text-to-video"),
                json!(false),
                &[],
                &[],
                files,
            )),
        ),
    ]);
    let s = setup(hub.clone(), system(16.0, 32.0)).await;
    let r = inspect(&s, custom).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let v = r.json();
    assert_eq!(v["connect"], "agent");
    assert_eq!(v["why"], "its pipeline is its own code (a custom pipeline)");
    assert_eq!(v["task"], "image");
    assert_eq!(v["versions"], json!([]));
    assert!(v["best"].is_null());
    let v = inspect(&s, unknown).await.json();
    assert_eq!(v["connect"], "agent");
    assert_eq!(v["why"], "OVS does not know the pipeline BrandNewPipeline");
    assert_eq!(v["task"], "video");
    // Not a standard repository: its smaller versions are not looked for.
    assert!(
        !hub.asked().iter().any(|u| u.contains("base_model")),
        "{:?}",
        hub.asked()
    );
    // With no GPU OVS can use (none, or an AMD card), images and video do not run on the CPU, whatever the agent
    // writes: no point asking it.
    for gpu in [
        ovs_core::models::gpu::Gpu::none(),
        ovs_core::models::gpu::Gpu {
            vendor: "amd".into(),
            name: "AMD Radeon RX 7900 XTX".into(),
            vram_gb: 24.0,
        },
    ] {
        s.models.set_system_for_tests(Some(SystemInfo {
            gpu,
            ..system(0.0, 64.0)
        }));
        for repo in [custom, unknown] {
            let v = inspect(&s, repo).await.json();
            assert_eq!(v["connect"], "cantRun", "{v}");
            assert_eq!(v["whyCode"], "noGpu", "{v}");
            assert_eq!(v["why"], "it needs a GPU, and this PC has none OVS can use");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kind_ovs_has_no_output_for_cant_run_here() {
    let id = "someone/chat-model";
    let hub = Hub::new(vec![(
        format!("api/models/{id}"),
        Some(repo_json(
            id,
            Some("text-generation"),
            json!(false),
            &[],
            &[],
            &[("config.json", 300), ("model.safetensors", 1_000_000_000)],
        )),
    )]);
    let s = setup(hub, system(16.0, 32.0)).await;
    let v = inspect(&s, id).await.json();
    assert_eq!(v["connect"], "cantRun");
    assert_eq!(
        v["why"],
        "it is a text-generation model, and OVS makes images, video, audio and captions"
    );
    assert!(v["task"].is_null());
    assert_eq!(v["versions"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gated_repo_without_an_account_says_connect() {
    let s = setup(Hub::new(flux_hub(json!("manual"))), system(16.0, 32.0)).await;
    let r = inspect(&s, FLUX).await;
    let e = &r.json()["error"];
    assert_eq!(
        (r.status, e["code"].as_str()),
        (409, Some("NeedsAccount")),
        "{e}"
    );
    assert_eq!(e["settings"], "accounts");
    assert_eq!(e["url"], format!("https://huggingface.co/{FLUX}"));
}

/// FLUX gated: its files (model_index.json) answer only with a token; whoami knows any token.
fn gated_hub() -> Arc<Hub> {
    let mut answers = flux_hub(json!("manual"));
    answers.push((
        "whoami-v2".into(),
        Some(json!({"name": "someone", "auth": {"accessToken": {"role": "read"}}})),
    ));
    Arc::new(Hub {
        answers,
        private: vec![index_key(FLUX)],
        asked: Mutex::new(vec![]),
        with_token: Mutex::new(vec![]),
        files: vec![],
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gated_repo_is_read_with_the_account_once_connected() {
    let hub = gated_hub();
    let s = setup(hub.clone(), system(16.0, 32.0)).await;
    ovs_core::secrets::write_hf(
        &*s.secrets,
        &ovs_core::secrets::HfCredential::pasted("hf_test_token"),
    )
    .unwrap();
    let r = inspect(&s, FLUX).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let v = r.json();
    assert_eq!(v["connect"], "ready");
    assert_eq!(v["gated"], true);
    assert_eq!(v["best"], "fp8");
    assert_eq!(version(&v, "fp8")["verdict"]["status"], "installable");
    // model_index.json of a gated repository answers only with the account's token, and only Hugging Face gets it.
    let sent = hub.with_token.lock().unwrap().clone();
    assert!(
        sent.iter()
            .any(|(u, t)| u.contains(&index_key(FLUX)) && t == "hf_test_token"),
        "{sent:?}"
    );
    assert!(
        sent.iter()
            .all(|(u, _)| u.starts_with("https://huggingface.co/"))
    );
    // Disconnected later: the kept answer is not shown; the inspection says to connect again.
    use ovs_core::secrets::Secrets;
    s.secrets.delete(ovs_core::secrets::HF_ACCOUNT).unwrap();
    let r = inspect(&s, FLUX).await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].as_str()),
        (409, Some("NeedsAccount"))
    );
}

/// A voice model OVS does not wire by itself: its own weights, and what others made smaller from it.
fn voice_hub() -> Vec<(String, Option<Value>)> {
    let repo = |id: &str, more: Value, files: &[(&str, u64)]| {
        let mut v = json!({"id": id, "sha": sha_of(id), "gated": false, "pipeline_tag": "text-to-speech", "tags": [],
            "siblings": files.iter().map(|(f, s)| json!({"rfilename": f, "size": s})).collect::<Vec<_>>()});
        for (k, x) in more.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    };
    let from = json!({"cardData": {"base_model": "acme/voice"}});
    let int4 = repo(
        "acme/voice-int4",
        from.clone(),
        &[
            ("model.safetensors", 21_500_000_000),
            ("codec.pth", 1_900_000_000),
        ],
    );
    let gguf = repo(
        "small/voice-gguf",
        from.clone(),
        &[
            ("voice-4bpw.gguf", 17_300_000_000),
            ("voice-2bpw.gguf", 8_600_000_000),
            ("README.md", 900),
        ],
    );
    let mut mlx = repo(
        "apple/voice-mlx",
        from,
        &[("model.safetensors", 9_000_000_000)],
    );
    mlx["library_name"] = json!("mlx");
    let own = repo(
        "acme/voice",
        json!({}),
        &[
            ("model-1.safetensors", 40_000_000_000),
            ("model-2.safetensors", 30_000_000_000),
            ("pytorch_model.bin", 70_000_000_000),
            ("config.json", 900),
        ],
    );
    vec![
        (
            "base_model%3Aquantized".into(),
            Some(json!([int4, gguf, mlx])),
        ),
        ("models/acme/voice-int4".into(), Some(int4.clone())),
        ("models/small/voice-gguf".into(), Some(gguf.clone())),
        ("models/apple/voice-mlx".into(), Some(mlx.clone())),
        ("models/acme/voice".into(), Some(own)),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_the_agent_wires_says_its_smaller_weights() {
    let s = setup(Hub::new(voice_hub()), system(24.0, 64.0)).await;
    let v = inspect(&s, "acme/voice").await.json();
    assert_eq!(v["connect"], "agent", "{v}");
    assert_eq!(v["versions"], json!([]));
    // The biggest first; what surely does not fit this card says so, the others may.
    let told: Vec<_> = v["weights"]
        .as_array()
        .unwrap_or_else(|| panic!("{v}"))
        .iter()
        .map(|w| {
            (
                w["repo"].as_str().unwrap(),
                w["file"].as_str(),
                w["sizeGb"].as_f64().unwrap(),
                w["tooBig"] == true,
            )
        })
        .collect();
    assert_eq!(
        told,
        [
            ("acme/voice", None, 70.0, true),
            ("acme/voice-int4", None, 23.4, true),
            ("small/voice-gguf", Some("voice-4bpw.gguf"), 17.3, false),
            ("small/voice-gguf", Some("voice-2bpw.gguf"), 8.6, false),
        ]
    );
    // A bigger card holds more of them.
    let s = setup(Hub::new(voice_hub()), system(32.0, 64.0)).await;
    let v = inspect(&s, "acme/voice").await.json();
    assert!(v["weights"][1]["tooBig"].is_null(), "{v}");
    // One OVS wires has its versions, and nothing said twice.
    let s = setup(Hub::new(flux_hub(json!(false))), system(16.0, 32.0)).await;
    assert!(inspect(&s, FLUX).await.json()["weights"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn inspections_are_cached() {
    let hub = Hub::new(flux_hub(json!(false)));
    let s = setup(hub.clone(), system(16.0, 32.0)).await;
    let first = inspect(&s, FLUX).await.json();
    let asked = hub.asked().len();
    assert!(asked >= 4, "{:?}", hub.asked());
    // Only the GGUF repository is read for its files, not the FP8 one.
    assert!(
        !hub.asked().iter().any(|u| u.contains("FLUX.1-dev-fp8")),
        "{:?}",
        hub.asked()
    );
    let again = inspect(&s, FLUX).await.json();
    assert_eq!(hub.asked().len(), asked, "{:?}", hub.asked());
    assert_eq!(first, again);
    // The PC and the user's quality are judged afresh: only Hugging Face's answers are kept.
    set_quality(&s, Quality::Fastest);
    assert_eq!(inspect(&s, FLUX).await.json()["best"], "fp8"); // fp8 fits 16 GB: the GPU multiplies it, the smaller GGUF is unpacked every step
    assert_eq!(hub.asked().len(), asked);
    // Forgetting the hub cache forgets the inspections too.
    s.models.forget_hub_cache();
    inspect(&s, FLUX).await;
    assert!(hub.asked().len() > asked);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repo_id_that_is_not_one_is_refused() {
    let s = setup(Hub::new(vec![]), system(16.0, 32.0)).await;
    let r = inspect(&s, "../etc").await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = s.core.api("GET", "/api/models/hf/inspect", None).await;
    assert_eq!(r.status, 400, "{}", r.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_core_call_answers_the_same() {
    let s = setup(Hub::new(flux_hub(json!(false))), system(16.0, 32.0)).await;
    let i = ovs_core::models::inspect::inspect(s.models.clone(), FLUX)
        .await
        .unwrap();
    assert_eq!(i.connect, ovs_core::models::inspect::Connect::Ready);
    assert_eq!(i.best.as_deref(), Some("fp8"));
    assert_eq!(
        serde_json::to_value(&i).unwrap(),
        inspect(&s, FLUX).await.json()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pc_too_small_for_every_version_cant_run_here() {
    // A 4 GB card with 8 GB of RAM: even with the GGUF Q4 the T5 encoder (9.5 GB) needs an 11.3 GB card, or 5.7 GB
    // with 11.3 GB of RAM to run slowly.
    let s = setup(Hub::new(flux_hub(json!(false))), system(4.0, 8.0)).await;
    let v = inspect(&s, FLUX).await.json();
    assert_eq!(v["connect"], "cantRun", "{v}");
    assert_eq!(
        v["why"],
        "even the smallest version (GGUF Q4) needs 11.3 GB of GPU memory, or 5.7 GB with 11.3 GB of RAM to run slowly; this PC has 4.0 GB of GPU memory and 8.0 GB of RAM"
    );
    // The same reason as a code and values, for the studio to say in the user's language.
    assert_eq!(v["whyCode"], "tooBig", "{v}");
    assert_eq!(
        v["whyParams"],
        json!({"label": "GGUF Q4", "needGb": "11.3", "slowGb": "5.7", "haveGb": "4.0", "ramGb": "8.0"})
    );
    // The versions stay, each with its verdict, so the user sees what was looked at.
    assert_eq!(version(&v, "q4")["verdict"]["status"], "tooBig");
    assert_eq!(v["task"], "image");
    // No GPU OVS can use: that is the reason.
    s.models.set_system_for_tests(Some(SystemInfo {
        gpu: ovs_core::models::gpu::Gpu::none(),
        ..system(0.0, 64.0)
    }));
    let v = inspect(&s, FLUX).await.json();
    assert_eq!(v["connect"], "cantRun");
    assert_eq!(v["why"], "it needs a GPU, and this PC has none OVS can use");
    assert_eq!(v["whyCode"], "noGpu", "{v}");
    // A PC where one version runs, however slowly, is not "can't run".
    s.models.set_system_for_tests(Some(system(8.0, 64.0)));
    assert_eq!(inspect(&s, FLUX).await.json()["connect"], "ready");
}

/// 8 GB of card and 32 GB of RAM: the GGUF Q4 and the T5 encoder would wait in 16.6 GB of RAM, and models may use half of
/// the 32. It was offered as slow, and after 17 GB of download every run was refused.
#[tokio::test(flavor = "multi_thread")]
async fn too_little_ram_for_the_waiting_parts_is_the_reason_and_the_setting_its_mend() {
    let s = setup(Hub::new(flux_hub(json!(false))), system(8.0, 32.0)).await;
    let v = inspect(&s, FLUX).await.json();
    assert_eq!(
        (&v["connect"], &v["whyCode"]),
        (&json!("cantRun"), &json!("noRam")),
        "{v}"
    );
    let why = v["why"].as_str().unwrap();
    assert!(why.contains("RAM for waiting models"), "{why}");
    assert_eq!(
        (&v["whyParams"]["mayGb"], &v["whyParams"]["more"]),
        (&json!("16.0"), &json!("yes"))
    );
    let r = &version(&v, "q4")["verdict"]["reasons"];
    assert_eq!(
        (&r["gpu"]["fit"], &r["shortOfRam"]["enoughWithMore"]),
        (&json!("noRam"), &json!(true))
    );
    // An install is refused with the same reason, before anything is fetched.
    let no = s
        .core
        .post(
            "/api/models/hf/install",
            json!({ "repo": FLUX, "version": "q4" }),
        )
        .await;
    let e = &no.json()["error"];
    assert_eq!((no.status, &e["code"]), (409, &json!("TooBig")), "{e}");
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains("RAM for waiting models"),
        "{e}"
    );
    // Set to More, it runs.
    ovs_core::settings::save_settings(
        &s.models.paths.home,
        &ovs_core::settings::Settings {
            engine_ram_share: 0.75,
            ..Default::default()
        },
    )
    .unwrap();
    let v = inspect(&s, FLUX).await.json();
    assert_eq!(v["connect"], "ready", "{v}");
    assert_eq!(version(&v, "q4")["verdict"]["status"], "slow");
}

#[tokio::test(flavor = "multi_thread")]
async fn another_account_reads_a_gated_repo_again() {
    let hub = gated_hub();
    let s = setup(hub.clone(), system(16.0, 32.0)).await;
    ovs_core::secrets::write_hf(
        &*s.secrets,
        &ovs_core::secrets::HfCredential::pasted("hf_first"),
    )
    .unwrap();
    assert_eq!(inspect(&s, FLUX).await.status, 200);
    let read_with = |token: &str| {
        hub.with_token
            .lock()
            .unwrap()
            .iter()
            .filter(|(u, t)| u.contains(&index_key(FLUX)) && t == token)
            .count()
    };
    // Each read: the probe of model_index.json, then model_index.json itself.
    assert_eq!(read_with("hf_first"), 2);
    // The user pastes another account's token: what the first one read is not reused.
    let r = s
        .core
        .api(
            "PUT",
            "/api/accounts/huggingface",
            Some(json!({"token": "hf_second"})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(inspect(&s, FLUX).await.status, 200);
    assert_eq!(read_with("hf_second"), 2);
    // Removing the account forgets them too (a later connection reads afresh).
    assert_eq!(
        s.core
            .api("DELETE", "/api/accounts/huggingface", None)
            .await
            .status,
        200
    );
    ovs_core::secrets::write_hf(
        &*s.secrets,
        &ovs_core::secrets::HfCredential::pasted("hf_second"),
    )
    .unwrap();
    assert_eq!(inspect(&s, FLUX).await.status, 200);
    assert_eq!(read_with("hf_second"), 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_core_call_refuses_an_id_that_is_not_one() {
    let hub = Hub::new(vec![]);
    let s = setup(hub.clone(), system(16.0, 32.0)).await;
    let e = ovs_core::models::inspect::inspect(s.models.clone(), "../etc")
        .await
        .unwrap_err();
    assert!(
        matches!(e, ovs_core::models::store::RepoError::Invalid(_)),
        "{e:?}"
    );
    let a = e.into_api("HubUnavailable");
    assert_eq!(a.status, axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(a.code, "Invalid");
    // Nothing was asked of Hugging Face.
    assert!(hub.asked().is_empty(), "{:?}", hub.asked());
}

const WAN: &str = "Wan-AI/Wan2.1-T2V-1.3B-Diffusers";

/// Wan 2.1 1.3B as Hugging Face has it: everything stored in float32 (its UMT5 text encoder 22.7 GB).
const WAN_FILES: &[(&str, u64)] = &[
    ("model_index.json", 400),
    ("scheduler/scheduler_config.json", 751),
    ("text_encoder/config.json", 854),
    (
        "text_encoder/model-00001-of-00005.safetensors",
        4_972_389_712,
    ),
    (
        "text_encoder/model-00002-of-00005.safetensors",
        4_899_225_672,
    ),
    (
        "text_encoder/model-00003-of-00005.safetensors",
        4_966_309_504,
    ),
    (
        "text_encoder/model-00004-of-00005.safetensors",
        4_999_880_704,
    ),
    (
        "text_encoder/model-00005-of-00005.safetensors",
        2_885_866_152,
    ),
    ("text_encoder/model.safetensors.index.json", 22_476),
    ("tokenizer/spiece.model", 4_548_313),
    ("tokenizer/tokenizer.json", 16_837_459),
    ("transformer/config.json", 465),
    (
        "transformer/diffusion_pytorch_model-00001-of-00002.safetensors",
        4_998_781_576,
    ),
    (
        "transformer/diffusion_pytorch_model-00002-of-00002.safetensors",
        677_289_072,
    ),
    (
        "transformer/diffusion_pytorch_model.safetensors.index.json",
        73_296,
    ),
    ("vae/config.json", 724),
    ("vae/diffusion_pytorch_model.safetensors", 507_591_892),
];

/// A safetensors file's start: its header (float32 tensors) and a little of the data.
fn fp32_safetensors() -> Vec<u8> {
    let header = json!({"__metadata__": {"format": "pt"},
        "blocks.0.attn.weight": {"dtype": "F32", "shape": [1536, 1536], "data_offsets": [0, 9437184]},
        "blocks.0.norm.weight": {"dtype": "F32", "shape": [1536], "data_offsets": [9437184, 9443328]}});
    let h = serde_json::to_vec(&header).unwrap();
    let mut out = (h.len() as u64).to_le_bytes().to_vec();
    out.extend(h);
    out.extend([0u8; 64]);
    out
}

fn wan_hub() -> Arc<Hub> {
    let sha = sha_of(WAN);
    let index = json!({
        "_class_name": "WanPipeline",
        "scheduler": ["diffusers", "UniPCMultistepScheduler"],
        "text_encoder": ["transformers", "UMT5EncoderModel"],
        "tokenizer": ["transformers", "T5TokenizerFast"],
        "transformer": ["diffusers", "WanTransformer3DModel"],
        "vae": ["diffusers", "AutoencoderKLWan"]
    });
    let mut repo = repo_json(
        WAN,
        Some("text-to-video"),
        json!(false),
        &[],
        &["diffusers"],
        WAN_FILES,
    );
    repo["cardData"]["license"] = json!("apache-2.0");
    Arc::new(Hub {
        answers: vec![
            (index_key(WAN), Some(index)),
            (quant_key(WAN), Some(json!([]))),
            (format!("api/models/{WAN}"), Some(repo)),
        ],
        private: vec![],
        asked: Mutex::new(vec![]),
        with_token: Mutex::new(vec![]),
        files: [
            "text_encoder/model-00001-of-00005.safetensors",
            "transformer/diffusion_pytorch_model-00001-of-00002.safetensors",
            "vae/diffusion_pytorch_model.safetensors",
        ]
        .iter()
        .map(|p| (format!("{WAN}/resolve/{sha}/{p}"), fp32_safetensors()))
        .collect(),
    })
}

/// GPU memory is what the engine loads (bf16; the decoder float32), not what the files weigh: Wan 2.1 1.3B, stored in
/// float32, needs a card of about 13 GB to run on the GPU (its text encoder 11.4 GB in bf16), not 24.5 GB; on an 8 GB
/// card with 32 GB of RAM it runs, slowly, instead of "Can't run here". The download is the files as they are. Only
/// the headers of the weights are read, never the weights.
#[tokio::test(flavor = "multi_thread")]
async fn fp32_weights_are_counted_as_loaded_in_bf16() {
    let hub = wan_hub();
    let s = setup(hub.clone(), system(8.0, 32.0)).await;
    let r = inspect(&s, WAN).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let v = r.json();
    assert_eq!(v["connect"], "ready", "{v}");
    let te: u64 = WAN_FILES
        .iter()
        .filter(|(f, _)| f.starts_with("text_encoder/"))
        .map(|(_, s)| *s)
        .sum();
    let bf16 = version(&v, "bf16");
    let need = bf16["vramGb"].as_f64().unwrap();
    assert!(
        (need - (te as f64 / 2e9 + 1.8)).abs() < 0.05,
        "the text encoder in bf16 and the card's margin: {need}"
    );
    for id in ["bf16", "fp8"] {
        assert_ne!(version(&v, id)["verdict"]["status"], "tooBig", "{v}");
    }
    assert_eq!(version(&v, "bf16")["verdict"]["status"], "slow", "{v}");
    let all: u64 = WAN_FILES.iter().map(|(_, s)| *s).sum();
    assert_eq!(version(&v, "bf16")["sizeGb"], json!(gb(all)));
    // Header reads only: ranges from the start of each part's first weights file, nothing whole.
    let asked = hub.asked();
    let ranged: Vec<&String> = asked.iter().filter(|u| u.contains(" bytes=")).collect();
    assert_eq!(ranged.len(), 3, "{asked:#?}");
    assert!(
        ranged.iter().all(|u| u.ends_with("bytes=0-262143")),
        "{ranged:?}"
    );
    assert!(
        !asked.iter().any(|u| u.ends_with(".safetensors")),
        "no weights read whole: {asked:#?}"
    );
}
