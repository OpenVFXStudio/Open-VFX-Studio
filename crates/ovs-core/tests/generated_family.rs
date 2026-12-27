//! Generated families (stage 2b, Decisions 1–4): a standard diffusers repository becomes a family with no code written
//! by hand, kept in the OVS home beside the shipped ones.
use crate::common;

use std::path::PathBuf;
use std::sync::Arc;

use common::{Tmp, repo_root};
use ovs_core::models::family::{self, Precision, Role};
use ovs_core::models::generated::{self, Standard, Task};
use ovs_core::models::hub::{HfModel, HfRepo};
use ovs_core::models::recipe;
use serde_json::{Map, Value, json};

const FLUX: &str = "black-forest-labs/FLUX.1-dev";

fn sha_of(id: &str) -> String {
    use sha2::Digest;
    let h = sha2::Sha256::digest(id.as_bytes());
    h.iter().map(|b| format!("{b:02x}")).collect::<String>()[..40].to_string()
}

fn model(id: &str, tag: Option<&str>, license: &str, gated: bool, base: &[&str]) -> HfModel {
    HfModel {
        id: id.into(),
        pipeline_tag: tag.map(str::to_string),
        library: Some("diffusers".into()),
        gated,
        license: Some(license.into()),
        license_name: None,
        downloads: 1000,
        likes: 0,
        last_modified: None,
        created_at: None,
        base_model: base.iter().map(|s| s.to_string()).collect(),
        tags: vec![],
    }
}

fn repo(m: HfModel, files: &[(&str, u64)]) -> HfRepo {
    HfRepo {
        sha: sha_of(&m.id),
        model: m,
        files: files.iter().map(|(f, s)| (f.to_string(), *s)).collect(),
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

fn flux() -> HfRepo {
    repo(
        model(FLUX, Some("text-to-image"), "other", true, &[]),
        FLUX_FILES,
    )
}

/// city96-style GGUFs: Q8_0 and Q4_K_M (plus files that are not versions).
fn flux_ggufs() -> HfRepo {
    repo(
        model(
            "city96/FLUX.1-dev-gguf",
            Some("text-to-image"),
            "other",
            false,
            &[FLUX],
        ),
        &[
            ("README.md", 2_000),
            ("flux1-dev-BF16.gguf", 23_800_000_000),
            ("flux1-dev-Q4_0.gguf", 6_790_000_000),
            ("flux1-dev-Q4_K_M.gguf", 6_930_000_000),
            ("flux1-dev-Q8_0.gguf", 12_700_000_000),
            ("flux1-dev-IQ2_XS.gguf", 3_000_000_000),
        ],
    )
}

fn gb(bytes: u64) -> f64 {
    (bytes as f64 / 1e9 * 100.0).round() / 100.0
}

fn folder(files: &[(&str, u64)], dir: &str) -> u64 {
    files
        .iter()
        .filter(|(f, _)| f.starts_with(&format!("{dir}/")))
        .map(|(_, s)| *s)
        .sum()
}

#[test]
fn a_flux_repo_becomes_a_family() {
    let base = flux();
    let index = flux_index();
    assert_eq!(
        generated::classify(&base, Some(&index)),
        Standard::Yes { task: Task::Image }
    );
    // The GGUF versions all come from one repository, the most downloaded one that is this model's denoiser: a
    // less-downloaded one's Q8 or Q6 is not mixed in; a "quantized" repo of another model is not a version of this one.
    let other_q8 = repo(
        model("someone/flux-q8", None, "other", false, &[FLUX]),
        &[("flux-Q8_0.gguf", 1_000)],
    );
    let not_flux = repo(
        model("x/other-gguf", None, "other", false, &["x/other"]),
        &[("other-Q6_K.gguf", 5_000_000_000)],
    );
    let underscored = repo(
        model("lab/flux-q6", None, "other", false, &[FLUX]),
        &[("FLUX.1-dev_Q6_K.gguf", 9_800_000_000)],
    );
    let g = generated::build(
        &base,
        &index,
        &[flux_ggufs(), other_q8, not_flux, underscored],
    )
    .unwrap();
    let f = &g.family;
    assert_eq!(f.id, "hf--black-forest-labs--flux.1-dev");
    assert_eq!(f.name, "FLUX.1-dev");
    assert!(f.generated);
    assert_eq!(f.pipeline.as_deref(), Some("diffusers:FluxPipeline"));
    assert_eq!(f.task.as_deref(), Some("image"));
    assert_eq!(
        f.parts.keys().cloned().collect::<Vec<_>>(),
        ["text_encoder", "text_encoder_2", "transformer", "vae"]
    );
    family::check(f, &f.id).unwrap();

    let sha = sha_of(FLUX);
    let tr = &f.parts["transformer"];
    assert_eq!(tr.role, Role::Denoiser);
    let ids: Vec<&str> = tr.variants.iter().map(|v| v.id.as_str()).collect();
    assert_eq!(ids, ["bf16", "fp8", "q8", "q4"]);
    let bf16 = &tr.variants[0];
    let tr_bytes = folder(FLUX_FILES, "transformer");
    assert_eq!(bf16.precision, Precision::Bf16);
    assert_eq!(bf16.files.repo, FLUX);
    assert_eq!(bf16.files.revision.as_deref(), Some(sha.as_str()));
    assert!(bf16.files.gated, "a gated repo's files say so");
    assert!(
        bf16.files
            .allow
            .iter()
            .any(|a| a == "transformer/diffusion_pytorch_model-00001-of-00003.safetensors")
    );
    assert!(
        bf16.files
            .allow
            .iter()
            .all(|a| a.starts_with("transformer/"))
    );
    assert_eq!(bf16.disk_gb, gb(tr_bytes));
    assert_eq!(bf16.vram_gb, gb(tr_bytes));
    let fp8 = &tr.variants[1];
    assert_eq!(fp8.precision, Precision::Fp8);
    assert_eq!(fp8.files, bf16.files);
    assert_eq!(fp8.disk_gb, gb(tr_bytes));
    assert_eq!(fp8.vram_gb, gb(tr_bytes / 2));
    let q8 = &tr.variants[2];
    assert_eq!(q8.precision, Precision::Q8);
    assert_eq!(q8.format, "gguf");
    assert_eq!(q8.file.as_deref(), Some("flux1-dev-Q8_0.gguf"));
    assert_eq!(q8.files.repo, "city96/FLUX.1-dev-gguf");
    assert_eq!(q8.files.allow, ["flux1-dev-Q8_0.gguf"]);
    assert_eq!(
        q8.files.revision.as_deref(),
        Some(sha_of("city96/FLUX.1-dev-gguf").as_str())
    );
    assert!(!q8.files.gated);
    assert_eq!(q8.disk_gb, 12.7);
    assert_eq!(q8.vram_gb, 13.97);
    let q4 = &tr.variants[3];
    assert_eq!(q4.files.repo, "city96/FLUX.1-dev-gguf");
    assert_eq!(q4.file.as_deref(), Some("flux1-dev-Q4_K_M.gguf"));
    assert_eq!(q4.disk_gb, 6.93);
    assert_eq!(q4.vram_gb, 7.62);

    for enc in ["text_encoder", "text_encoder_2"] {
        let p = &f.parts[enc];
        assert_eq!(p.role, Role::Encoder);
        assert_eq!(p.variants.len(), 1);
        assert_eq!(p.variants[0].id, "bf16");
        assert_eq!(p.variants[0].disk_gb, gb(folder(FLUX_FILES, enc)));
        assert_eq!(p.variants[0].vram_gb, p.variants[0].disk_gb);
    }
    let vae = &f.parts["vae"];
    assert_eq!(vae.role, Role::Decoder);
    assert_eq!(vae.precision.as_deref(), Some("fp32"));
    let vae_bytes = folder(FLUX_FILES, "vae");
    assert_eq!(vae.variants[0].disk_gb, gb(vae_bytes));
    assert_eq!(vae.variants[0].vram_gb, gb(vae_bytes * 2));

    // family.py: the shim over the engine's generic module, with the parts' classes.
    assert_eq!(
        g.family_py.lines().next(),
        Some("from ovs_engine import generic  # generated by OVS")
    );
    assert!(
        g.family_py
            .contains(r#""transformer": "diffusers:FluxTransformer2DModel""#)
    );
    assert!(
        g.family_py
            .contains(r#""text_encoder_2": "transformers:T5EncoderModel""#)
    );
    assert!(!g.family_py.contains("tokenizer"), "{}", g.family_py);
    assert!(
        g.family_py
            .contains(r#"build, run = generic.family("diffusers:FluxPipeline", "image")"#)
    );

    // The recipe: the shared files at the base commit, the form, the licence.
    let r = &g.recipe;
    assert_eq!(r.id, f.id);
    assert_eq!(r.family.as_deref(), Some(f.id.as_str()));
    assert_eq!(r.source.as_deref(), Some("huggingface"));
    assert_eq!(r.kind, "image");
    assert_eq!(r.output, "image");
    assert_eq!(
        r.summary,
        "Generated from black-forest-labs/FLUX.1-dev (FluxPipeline)"
    );
    assert_eq!(r.license, "other");
    assert!(!r.commercial);
    assert!(!r.reviewed);
    assert!(r.runner.is_none());
    assert_eq!(r.files.len(), 1);
    let shared = &r.files[0];
    assert_eq!(shared.repo, FLUX);
    assert_eq!(shared.revision.as_deref(), Some(sha.as_str()));
    assert!(shared.gated);
    for want in [
        "model_index.json",
        "scheduler/scheduler_config.json",
        "tokenizer/vocab.json",
        "tokenizer_2/spiece.model",
        "transformer/config.json",
        "text_encoder/config.json",
        "vae/config.json",
    ] {
        assert!(shared.allow.iter().any(|a| a == want), "{want}: {shared:?}");
    }
    assert!(
        !shared.allow.iter().any(|a| a.ends_with(".safetensors")
            || a.ends_with(".md")
            || !a.contains('/') && a != "model_index.json"),
        "{shared:?}"
    );
    let ids: Vec<&str> = r.inputs.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ids, ["prompt", "aspect", "steps", "seed"]);
    let filled =
        recipe::check_inputs(r, &Map::from_iter([("prompt".into(), json!("a cat"))])).unwrap();
    assert_eq!(filled["aspect"], json!("1:1"));
    // No steps given: none sent, so the pipeline uses its own default (a distilled model's 4, a full one's 28 or 50).
    assert!(filled.get("steps").is_none(), "{filled:?}");
    let steps = r.inputs.iter().find(|i| i.id == "steps").unwrap();
    assert_eq!(steps.default, None);
    assert!(
        recipe::check_inputs(
            r,
            &Map::from_iter([("prompt".into(), json!("a")), ("steps".into(), json!(101))])
        )
        .is_err()
    );
}

fn wan_index() -> Value {
    json!({
        "_class_name": "WanPipeline",
        "_diffusers_version": "0.33.0.dev0",
        "scheduler": ["diffusers", "UniPCMultistepScheduler"],
        "text_encoder": ["transformers", "UMT5EncoderModel"],
        "tokenizer": ["transformers", "T5TokenizerFast"],
        "transformer": ["diffusers", "WanTransformer3DModel"],
        "transformer_2": [null, null],
        "boundary_ratio": null,
        "expand_timesteps": false,
        "vae": ["diffusers", "AutoencoderKLWan"]
    })
}

const WAN: &str = "Wan-AI/Wan2.1-T2V-1.3B-Diffusers";
const WAN_FILES: &[(&str, u64)] = &[
    ("model_index.json", 400),
    ("scheduler/scheduler_config.json", 300),
    ("text_encoder/config.json", 800),
    (
        "text_encoder/model-00001-of-00002.safetensors",
        4_900_000_000,
    ),
    (
        "text_encoder/model-00002-of-00002.safetensors",
        4_500_000_000,
    ),
    ("text_encoder/model.safetensors.index.json", 20_000),
    ("tokenizer/spiece.model", 4_500_000),
    ("tokenizer/tokenizer.json", 16_000_000),
    ("transformer/config.json", 500),
    (
        "transformer/diffusion_pytorch_model.safetensors",
        5_680_000_000,
    ),
    ("vae/config.json", 700),
    ("vae/diffusion_pytorch_model.safetensors", 507_000_000),
];

fn wan() -> HfRepo {
    repo(
        model(WAN, Some("text-to-video"), "apache-2.0", false, &[]),
        WAN_FILES,
    )
}

#[test]
fn a_video_repo_is_a_video_family() {
    let base = wan();
    let index = wan_index();
    assert_eq!(
        generated::classify(&base, Some(&index)),
        Standard::Yes { task: Task::Video }
    );
    let g = generated::build(&base, &index, &[]).unwrap();
    family::check(&g.family, &g.family.id).unwrap();
    assert_eq!(g.family.task.as_deref(), Some("video"));
    // A new family says which add-ons it takes (the pipeline table), made for its repository.
    let ad = g.family.addons.clone().unwrap();
    assert!(ad.lora && !ad.controlnet && !ad.ipadapter, "{ad:?}");
    assert_eq!(ad.base, [g.recipe.repo.clone().unwrap()]);
    assert_eq!(
        g.family.parts.keys().cloned().collect::<Vec<_>>(),
        ["text_encoder", "transformer", "vae"]
    );
    let ids: Vec<&str> = g.family.parts["transformer"]
        .variants
        .iter()
        .map(|v| v.id.as_str())
        .collect();
    assert_eq!(ids, ["bf16", "fp8"]);
    assert!(!g.family.parts["vae"].variants[0].files.gated);
    assert!(
        g.family_py
            .contains(r#"build, run = generic.family("diffusers:WanPipeline", "video")"#)
    );
    let r = &g.recipe;
    assert_eq!(r.kind, "video");
    assert_eq!(r.output, "video");
    assert_eq!(r.capabilities, ["text-to-video"]);
    assert_eq!(r.license, "apache-2.0");
    assert!(r.commercial);
    let frames = r.inputs.iter().find(|i| i.id == "frames").unwrap();
    assert_eq!(frames.kind, "integer");
    assert_eq!(frames.default, Some(json!(49)));
    assert_eq!((frames.min, frames.max), (Some(9.0), Some(241.0)));
}

fn tagged(mut m: HfModel, library: Option<&str>, tags: &[&str]) -> HfModel {
    m.library = library.map(str::to_string);
    m.tags = tags.iter().map(|t| t.to_string()).collect();
    m
}

/// The transformer's GGUF versions, as (id, repo, file).
fn gguf_versions(g: &generated::Generated, part: &str) -> Vec<(String, String, String)> {
    g.family.parts[part]
        .variants
        .iter()
        .filter(|v| v.format == "gguf")
        .map(|v| {
            (
                v.id.clone(),
                v.files.repo.clone(),
                v.file.clone().unwrap_or_default(),
            )
        })
        .collect()
}

/// Hugging Face's `base_model:quantized:` search also finds repositories that are not this model's denoiser in GGUF
/// (seen live for SDXL and FLUX.1-dev, 2026-12-09): whole stable-diffusion.cpp checkpoints (UNet, text encoders and VAE
/// in one file), inpainting models, collections of finetunes, single finetunes under another name, VAE-only files and
/// whole checkpoints with the text encoder inside. None of them is taken, even when more downloaded; city96's is.
#[test]
fn only_this_models_denoiser_ggufs_are_versions() {
    let q = |id: &str, files: &[(&str, u64)]| {
        repo(
            model(id, Some("text-to-image"), "other", false, &[FLUX]),
            files,
        )
    };
    let sd_cpp = repo(
        tagged(
            model(
                "kostakoff/FLUX.1-dev-GGUF",
                Some("text-to-image"),
                "other",
                false,
                &[FLUX],
            ),
            None,
            &["gguf", "stable-diffusion.cpp", "sd.cpp"],
        ),
        &[
            ("flux1-dev-Q8_0.gguf", 12_840_000_000),
            ("flux1-dev-Q4_0.gguf", 6_930_000_000),
        ],
    );
    let sd_cpp_lib = repo(
        tagged(
            model(
                "flammen/FLUX.1-dev-GGUF",
                Some("text-to-image"),
                "other",
                false,
                &[FLUX],
            ),
            Some("stable-diffusion-cpp"),
            &["gguf"],
        ),
        &[("flux1-dev-q8_0.gguf", 12_840_000_000)],
    );
    let inpaint = repo(
        tagged(
            model(
                "gpustack/FLUX.1-dev-inpainting-GGUF",
                Some("text-to-image"),
                "other",
                false,
                &[FLUX],
            ),
            Some("diffusers"),
            &["gguf", "inpainting"],
        ),
        &[("flux1-dev-inpainting-Q8_0.gguf", 12_900_000_000)],
    );
    let collection = q(
        "Old-Fisherman/FLUX.1-dev_Finetune_GGUF_Files",
        &[
            ("GGUF_Models/aamFlux_v10_Q8_0.gguf", 12_700_000_000),
            ("GGUF_Models/innovision_v10_Q4_K_S.gguf", 6_800_000_000),
            ("GGUF_Models/flux1-dev_Q5_K_M.gguf", 8_400_000_000),
        ],
    );
    let finetune = q(
        "pyys/Persephone-Flux-2.0-Q8-GGUF",
        &[("Persephone_Flux_2.0_Q8_0.gguf", 12_710_000_000)],
    );
    let vae = q(
        "chatpig/FLUX.1-dev-vae-gguf",
        &[("flux1-dev-vae-Q8_0.gguf", 170_000_000)],
    );
    let all_in_one = q(
        "someone/FLUX.1-dev-all-in-one-GGUF",
        &[("flux1-dev-Q8_0.gguf", 22_400_000_000)],
    );
    let g = generated::build(
        &flux(),
        &flux_index(),
        &[
            sd_cpp,
            sd_cpp_lib,
            inpaint,
            collection,
            finetune,
            vae,
            all_in_one,
            flux_ggufs(),
        ],
    )
    .unwrap();
    let city96 = "city96/FLUX.1-dev-gguf".to_string();
    assert_eq!(
        gguf_versions(&g, "transformer"),
        [
            ("q8".into(), city96.clone(), "flux1-dev-Q8_0.gguf".into()),
            ("q4".into(), city96, "flux1-dev-Q4_K_M.gguf".into()),
        ]
    );
}

/// A repository named for the model whose files are named only for the part (Teriks' Wan 2.1 1.3B quants, made for
/// ComfyUI) is this model's denoiser; one file out of the size a version of this denoiser has is dropped, not the rest.
#[test]
fn a_parts_quants_named_by_their_repository_are_versions() {
    let teriks = repo(
        tagged(
            model(
                "Teriks/Wan2.1-T2V-1.3B-quants",
                None,
                "apache-2.0",
                false,
                &[WAN],
            ),
            None,
            &["gguf", "comfyui"],
        ),
        &[
            ("transformer-Q8_0-comfy.gguf", 1_510_000_000),
            ("transformer-Q5_0-comfy.gguf", 980_000_000),
            ("transformer-Q4_0-comfy.gguf", 50_000_000),
            ("transformer-IQ4_XS-comfy.gguf", 760_000_000),
        ],
    );
    let g = generated::build(&wan(), &wan_index(), &[teriks]).unwrap();
    let got: Vec<String> = gguf_versions(&g, "transformer")
        .into_iter()
        .map(|(id, _, _)| id)
        .collect();
    assert_eq!(got, ["q8", "q5"]);
}

/// The reason a repository needs the agent or cannot run comes with a code and its values, so the studio says it in the
/// user's language; the English words stay for agents.
#[test]
fn every_reason_has_a_code_and_its_values() {
    let why = |s: Standard| match s {
        Standard::Agent(w) | Standard::CantRun(w) => w,
        Standard::Yes { .. } => panic!("standard"),
    };
    let mut index = flux_index();
    index["_class_name"] = json!("MyFancyPipeline");
    let w = why(generated::classify(&flux(), Some(&index)));
    assert_eq!(w.code, "unknownPipeline");
    assert_eq!(
        w.params.get("class").map(String::as_str),
        Some("MyFancyPipeline")
    );
    assert!(w.text.contains("MyFancyPipeline"));

    let mut index = flux_index();
    index["transformer"] = json!(["my_lib", "X"]);
    let w = why(generated::classify(&flux(), Some(&index)));
    assert_eq!(w.code, "componentLibrary");
    assert_eq!(
        w.params.get("name").map(String::as_str),
        Some("transformer")
    );
    assert_eq!(w.params.get("lib").map(String::as_str), Some("my_lib"));

    let w = why(generated::classify(&flux(), None));
    assert_eq!(w.code, "noModelIndex");

    let mut text = flux();
    text.model.pipeline_tag = Some("text-generation".into());
    let w = why(generated::classify(&text, Some(&flux_index())));
    assert_eq!(w.code, "kind");
    assert_eq!(
        w.params.get("tag").map(String::as_str),
        Some("text-generation")
    );

    let mut video = flux();
    video.model.pipeline_tag = Some("text-to-video".into());
    let w = why(generated::classify(&video, Some(&flux_index())));
    assert_eq!(w.code, "tagMismatch");
    assert_eq!(
        w.params.get("class").map(String::as_str),
        Some("FluxPipeline")
    );
    assert_eq!(
        w.params.get("says").map(String::as_str),
        Some("text-to-video")
    );
}

fn is_agent(s: &Standard) -> bool {
    matches!(s, Standard::Agent(why) if !why.is_empty())
}

#[test]
fn odd_repos_need_the_agent() {
    // A pipeline class OVS does not know.
    let mut index = flux_index();
    index["_class_name"] = json!("MyFancyPipeline");
    let s = generated::classify(&flux(), Some(&index));
    assert!(is_agent(&s), "{s:?}");
    assert!(generated::build(&flux(), &index, &[]).is_err());

    // A custom pipeline from the repo's own file.
    let mut index = flux_index();
    index["_class_name"] = json!(["pipeline", "MyPipeline"]);
    assert!(is_agent(&generated::classify(&flux(), Some(&index))));

    // A component from another library.
    let mut index = flux_index();
    index["transformer"] = json!(["my_lib", "X"]);
    let s = generated::classify(&flux(), Some(&index));
    assert!(is_agent(&s), "{s:?}");
    assert!(generated::build(&flux(), &index, &[]).is_err());

    // A class name OVS does not read: said as such, not as another library.
    let mut index = flux_index();
    index["vae"] = json!(["diffusers", "Auto-Encoder"]);
    let s = generated::classify(&flux(), Some(&index));
    assert!(
        matches!(&s, Standard::Agent(why) if why.contains("Auto-Encoder") && !why.contains("not diffusers")),
        "{s:?}"
    );

    // No pipeline named at all: not called a custom pipeline.
    let mut index = flux_index();
    index.as_object_mut().unwrap().remove("_class_name");
    let s = generated::classify(&flux(), Some(&index));
    assert!(
        matches!(&s, Standard::Agent(why) if why.contains("names no pipeline")),
        "{s:?}"
    );

    // The repository says it runs its own code.
    let mut m = model(FLUX, Some("text-to-image"), "other", true, &[]);
    m.tags = vec!["diffusers".into(), "custom_code".into()];
    let s = generated::classify(&repo(m, FLUX_FILES), Some(&flux_index()));
    assert!(
        matches!(&s, Standard::Agent(why) if why.contains("own code")),
        "{s:?}"
    );

    // A part name that is not a plain folder name.
    let mut index = flux_index();
    index["../evil"] = json!(["diffusers", "AutoencoderKL"]);
    assert!(is_agent(&generated::classify(&flux(), Some(&index))));

    // Remote code: Python at the top of the repo.
    let mut files = FLUX_FILES.to_vec();
    files.push(("pipeline.py", 3_000));
    let code = repo(
        model(FLUX, Some("text-to-image"), "other", true, &[]),
        &files,
    );
    let s = generated::classify(&code, Some(&flux_index()));
    assert!(is_agent(&s), "{s:?}");

    // Another kind of repo with weights but no model_index.json (a single-file checkpoint).
    let single = repo(
        model("x/single", Some("text-to-image"), "apache-2.0", false, &[]),
        &[("model.safetensors", 5_000_000_000)],
    );
    assert!(is_agent(&generated::classify(&single, None)));

    // A known pipeline whose repo says it is another kind.
    let tagged = repo(
        model(FLUX, Some("image-to-image"), "other", true, &[]),
        FLUX_FILES,
    );
    assert!(is_agent(&generated::classify(&tagged, Some(&flux_index()))));

    // No weights at all: nothing OVS (or the agent) can run.
    let empty = repo(
        model("x/empty", Some("text-to-image"), "apache-2.0", false, &[]),
        &[("README.md", 100), ("model_index.json", 300)],
    );
    let s = generated::classify(&empty, Some(&flux_index()));
    assert!(
        matches!(&s, Standard::CantRun(why) if why.contains("weights")),
        "{s:?}"
    );
    assert!(generated::build(&empty, &flux_index(), &[]).is_err());

    // A kind OVS has no output for.
    let llm = repo(
        model("x/llm", Some("text-generation"), "apache-2.0", false, &[]),
        &[("config.json", 100), ("model.safetensors", 1_000_000)],
    );
    assert!(matches!(
        generated::classify(&llm, None),
        Standard::CantRun(_)
    ));
}

/// SDXL base keeps ONNX, OpenVINO, `.bin` and fp16 copies beside its safetensors: none of them is a "small file".
#[test]
fn only_config_files_are_small_files() {
    let index = json!({
        "_class_name": "StableDiffusionXLPipeline",
        "_diffusers_version": "0.19.0.dev0",
        "force_zeros_for_empty_prompt": true,
        "scheduler": ["diffusers", "EulerDiscreteScheduler"],
        "text_encoder": ["transformers", "CLIPTextModel"],
        "text_encoder_2": ["transformers", "CLIPTextModelWithProjection"],
        "tokenizer": ["transformers", "CLIPTokenizer"],
        "tokenizer_2": ["transformers", "CLIPTokenizer"],
        "unet": ["diffusers", "UNet2DConditionModel"],
        "vae": ["diffusers", "AutoencoderKL"]
    });
    let files: &[(&str, u64)] = &[
        ("model_index.json", 609),
        ("sd_xl_base_1.0.safetensors", 6_938_078_334),
        ("scheduler/scheduler_config.json", 479),
        ("text_encoder/config.json", 565),
        ("text_encoder/model.safetensors", 492_265_168),
        ("text_encoder/model.fp16.safetensors", 246_144_152),
        ("text_encoder/model.onnx", 492_587_457),
        ("text_encoder/openvino_model.xml", 1_057_789),
        ("text_encoder/openvino_model.bin", 492_242_672),
        ("text_encoder_2/config.json", 575),
        ("text_encoder_2/model.safetensors", 2_778_702_264),
        ("text_encoder_2/model.onnx", 1_041_992),
        ("text_encoder_2/model.onnx_data", 2_778_639_360),
        ("tokenizer/merges.txt", 524_619),
        ("tokenizer/special_tokens_map.json", 460),
        ("tokenizer/tokenizer_config.json", 737),
        ("tokenizer/vocab.json", 1_059_962),
        ("tokenizer_2/merges.txt", 524_619),
        ("tokenizer_2/vocab.json", 1_059_962),
        ("tokenizer_2/chat_template.jinja", 1_200),
        // A config-named file far too big to be one.
        ("tokenizer_2/huge.json", 60_000_000),
        ("unet/config.json", 1_680),
        ("unet/diffusion_pytorch_model.safetensors", 10_270_077_736),
        (
            "unet/diffusion_pytorch_model.fp16.safetensors",
            5_135_149_760,
        ),
        ("unet/diffusion_pytorch_model.bin", 10_270_141_669),
        ("unet/model.onnx", 7_293_842),
        ("unet/model.onnx_data", 10_269_854_720),
        ("unet/openvino_model.xml", 3_345_678),
        ("vae/config.json", 642),
        ("vae/diffusion_pytorch_model.safetensors", 334_643_268),
        ("vae_decoder/model.onnx", 198_093_688),
    ];
    let base = repo(
        model(
            "stabilityai/stable-diffusion-xl-base-1.0",
            Some("text-to-image"),
            "openrail++",
            false,
            &[],
        ),
        files,
    );
    let g = generated::build(&base, &index, &[]).unwrap();
    family::check(&g.family, &g.family.id).unwrap();
    let unet = &g.family.parts["unet"];
    assert_eq!(unet.role, Role::Denoiser);
    assert_eq!(
        unet.variants[0].files.allow,
        [
            "unet/config.json",
            "unet/diffusion_pytorch_model.safetensors"
        ]
    );
    assert_eq!(
        g.family.parts["text_encoder_2"].variants[0].files.allow,
        [
            "text_encoder_2/config.json",
            "text_encoder_2/model.safetensors"
        ]
    );
    let mut all: Vec<&String> = g.recipe.files[0].allow.iter().collect();
    for p in g.family.parts.values() {
        for v in &p.variants {
            all.extend(&v.files.allow);
        }
    }
    for a in &all {
        assert!(
            !(a.contains("onnx")
                || a.contains("openvino")
                || a.ends_with(".bin")
                || a.contains(".fp16.")
                || a.ends_with("huge.json")),
            "{a} downloads"
        );
    }
    let shared = &g.recipe.files[0].allow;
    assert!(
        shared
            .iter()
            .any(|a| a == "tokenizer_2/chat_template.jinja")
    );
    assert!(shared.iter().any(|a| a == "tokenizer_2/merges.txt"));
    assert!(shared.iter().any(|a| a == "unet/config.json"));
    assert_eq!(g.recipe.license, "openrail++");
    assert!(g.recipe.commercial);
}

struct NoFetch;
impl ovs_core::agent_install::Fetch for NoFetch {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::Error::other(format!("no network in tests: {url}")))
    }
}

#[test]
fn home_families_are_found_and_shipped_wins() {
    let tmp = Tmp::new("ovs-genfam-");
    let shipped = tmp.path().join("shipped families");
    let home = tmp.path().join("홈 home");
    let zit = repo_root().join("crates/ovs-core/tests/fixtures/z-image-turbo");
    std::fs::create_dir_all(shipped.join("z-image-turbo")).unwrap();
    std::fs::copy(
        zit.join("family.json"),
        shipped.join("z-image-turbo").join("family.json"),
    )
    .unwrap();
    let models = crate::common::models(
        tmp.path().join("recipes"),
        PathBuf::from("engine"),
        home.clone(),
        ovs_core::process::real_spawner(),
        Arc::new(NoFetch),
        None,
    )
    .with_families_dir(shipped.clone());
    assert_eq!(
        models.paths.home_families(),
        home.join("models").join("families")
    );

    // A generated family, written to the home.
    let g = generated::build(&flux(), &flux_index(), &[flux_ggufs()]).unwrap();
    generated::write(&home, &g).unwrap();
    let fid = g.family.id.clone();
    let dir = home.join("models").join("families").join(&fid);
    assert!(dir.join("family.json").is_file());
    assert_eq!(
        std::fs::read_to_string(dir.join("family.py")).unwrap(),
        g.family_py
    );
    assert!(
        home.join("models")
            .join("recipes")
            .join(&fid)
            .join("recipe.json")
            .is_file()
    );

    // A home family with a shipped family's id does not replace it.
    let mut fake: Value =
        serde_json::from_str(&std::fs::read_to_string(zit.join("family.json")).unwrap()).unwrap();
    fake["name"] = json!("Not the shipped one");
    let fake_dir = models.paths.home_families().join("z-image-turbo");
    std::fs::create_dir_all(&fake_dir).unwrap();
    std::fs::write(fake_dir.join("family.json"), fake.to_string()).unwrap();

    let found = models.family(&fid).expect("the home family is found");
    assert_eq!(found.dir, dir);
    assert!(found.generated);
    assert_eq!(found.parts, g.family.parts);
    let z = models.family("z-image-turbo").unwrap();
    assert_eq!(z.name, "Z-Image Turbo");
    assert_eq!(z.dir, shipped.join("z-image-turbo"));
    let all = models.families();
    assert_eq!(all.len(), 2);
    assert_eq!(all["z-image-turbo"].name, "Z-Image Turbo");
    assert!(all.contains_key(&fid));

    // Its recipe is one of the models OVS knows, pointing to the family.
    let r = models.recipe(&fid).expect("the generated recipe reads");
    assert_eq!(r.family.as_deref(), Some(fid.as_str()));
    assert_eq!(r.inputs, g.recipe.inputs);
}

/// Many repositories store weights in float32 while the engine loads them in bf16 (the decoder in float32): GPU memory
/// is counted as loaded, the download as stored. SDXL base keeps an fp16 copy of half the size beside each float32
/// file, which says so without reading anything more.
#[test]
fn fp32_weights_with_fp16_copies_count_at_their_loaded_size() {
    let index = json!({
        "_class_name": "StableDiffusionXLPipeline",
        "scheduler": ["diffusers", "EulerDiscreteScheduler"],
        "text_encoder": ["transformers", "CLIPTextModel"],
        "text_encoder_2": ["transformers", "CLIPTextModelWithProjection"],
        "tokenizer": ["transformers", "CLIPTokenizer"],
        "tokenizer_2": ["transformers", "CLIPTokenizer"],
        "unet": ["diffusers", "UNet2DConditionModel"],
        "vae": ["diffusers", "AutoencoderKL"]
    });
    let files: &[(&str, u64)] = &[
        ("model_index.json", 609),
        ("scheduler/scheduler_config.json", 479),
        ("text_encoder/config.json", 565),
        ("text_encoder/model.fp16.safetensors", 246_144_152),
        ("text_encoder/model.safetensors", 492_265_168),
        ("text_encoder_2/config.json", 575),
        ("text_encoder_2/model.fp16.safetensors", 1_389_382_176),
        ("text_encoder_2/model.safetensors", 2_778_702_264),
        ("tokenizer/tokenizer_config.json", 737),
        ("tokenizer_2/tokenizer_config.json", 725),
        ("unet/config.json", 1_680),
        (
            "unet/diffusion_pytorch_model.fp16.safetensors",
            5_135_149_760,
        ),
        ("unet/diffusion_pytorch_model.safetensors", 10_270_077_736),
        ("vae/config.json", 642),
        ("vae/diffusion_pytorch_model.fp16.safetensors", 167_335_342),
        ("vae/diffusion_pytorch_model.safetensors", 334_643_268),
    ];
    let base = repo(
        model(
            "stabilityai/stable-diffusion-xl-base-1.0",
            Some("text-to-image"),
            "openrail++",
            false,
            &[],
        ),
        files,
    );
    let g = generated::build(&base, &index, &[]).unwrap();
    let part = |p: &str| g.family.parts[p].clone();
    let stored = |p: &str| {
        folder(files, p)
            - files
                .iter()
                .filter(|(f, _)| f.starts_with(&format!("{p}/")) && f.contains(".fp16."))
                .map(|(_, s)| *s)
                .sum::<u64>()
    };
    let half = |p: &str| (stored(p) as f64 / 2e9 * 100.0).round() / 100.0;
    // The download is the float32 files as they are.
    assert_eq!(part("unet").variants[0].disk_gb, gb(stored("unet")));
    // In bf16, half of that; FP8 a quarter.
    assert_eq!(part("unet").variants[0].vram_gb, half("unet"));
    assert_eq!(
        part("unet").variants[1].vram_gb,
        (stored("unet") as f64 / 4e9 * 100.0).round() / 100.0
    );
    for enc in ["text_encoder", "text_encoder_2"] {
        assert_eq!(part(enc).variants[0].disk_gb, gb(stored(enc)), "{enc}");
        assert_eq!(part(enc).variants[0].vram_gb, half(enc), "{enc}");
    }
    // The decoder runs in float32: as stored.
    assert_eq!(part("vae").variants[0].vram_gb, gb(stored("vae")));
    let sum: f64 = g.family.parts.values().map(|p| p.variants[0].vram_gb).sum();
    assert_eq!(g.recipe.vram_gb, (sum * 100.0).round() / 100.0);
}

/// What OVS read of each part's stored type (bytes per weight, from its safetensors header) is how its GPU memory is
/// counted: Wan 2.1 1.3B stores everything in float32 (its UMT5 text encoder 22.7 GB, 11.4 GB loaded).
#[test]
fn a_parts_stored_type_sets_its_gpu_memory() {
    let stored: generated::Stored = [
        ("text_encoder".to_string(), 4.0),
        ("transformer".to_string(), 4.0),
        ("vae".to_string(), 4.0),
    ]
    .into();
    let g = generated::build_with(&wan(), &wan_index(), &[], &stored).unwrap();
    let p = &g.family.parts;
    let te = folder(WAN_FILES, "text_encoder") - 20_000 - 800;
    let tr = folder(WAN_FILES, "transformer");
    let vae = folder(WAN_FILES, "vae");
    let te_all = folder(WAN_FILES, "text_encoder");
    assert_eq!(p["text_encoder"].variants[0].disk_gb, gb(te_all));
    assert!((p["text_encoder"].variants[0].vram_gb - gb(te) / 2.0).abs() < 0.011);
    assert_eq!(
        p["transformer"].variants[0].vram_gb,
        (tr as f64 / 2e9 * 100.0).round() / 100.0
    );
    assert_eq!(
        p["transformer"].variants[1].vram_gb,
        (tr as f64 / 4e9 * 100.0).round() / 100.0
    );
    assert_eq!(p["vae"].variants[0].vram_gb, gb(vae));
    // Not read: counted as stored in bf16, as before (the decoder twice that, in float32).
    let g = generated::build(&wan(), &wan_index(), &[]).unwrap();
    assert_eq!(g.family.parts["transformer"].variants[0].vram_gb, gb(tr));
    assert_eq!(g.family.parts["vae"].variants[0].vram_gb, gb(vae * 2));
}

#[test]
fn a_generated_recipe_keeps_the_licence_name_and_reads_non_commercial() {
    let mut base = flux();
    base.model.license_name = Some("flux-1-dev-non-commercial-license".into());
    let g = generated::build(&base, &flux_index(), &[flux_ggufs()]).unwrap();
    assert_eq!(
        g.recipe.license_name.as_deref(),
        Some("flux-1-dev-non-commercial-license")
    );
    let l = ovs_core::licence::recipe_label(&g.recipe);
    assert_eq!(l.use_, ovs_core::licence::Use::NonCommercial);
    assert_eq!(
        ovs_core::licence::why(Some(&g.recipe.license), g.recipe.license_name.as_deref()),
        Some("bfl")
    );
}

/// M12: a fine-tuned model's add-ons. A repository whose card names its base model (`base_model:
/// stabilityai/stable-diffusion-xl-base-1.0`) takes add-ons made for that base as well as for itself (one level: the
/// base's own base is not read).
#[test]
fn a_fine_tuned_family_takes_its_base_models_addons() {
    let index = json!({
        "_class_name": "StableDiffusionXLPipeline",
        "_diffusers_version": "0.30.0",
        "scheduler": ["diffusers", "EulerDiscreteScheduler"],
        "text_encoder": ["transformers", "CLIPTextModel"],
        "text_encoder_2": ["transformers", "CLIPTextModelWithProjection"],
        "tokenizer": ["transformers", "CLIPTokenizer"],
        "tokenizer_2": ["transformers", "CLIPTokenizer"],
        "unet": ["diffusers", "UNet2DConditionModel"],
        "vae": ["diffusers", "AutoencoderKL"]
    });
    let files: &[(&str, u64)] = &[
        ("model_index.json", 609),
        ("scheduler/scheduler_config.json", 479),
        ("text_encoder/config.json", 565),
        ("text_encoder/model.safetensors", 492_265_168),
        ("text_encoder_2/config.json", 575),
        ("text_encoder_2/model.safetensors", 2_778_702_264),
        ("tokenizer/vocab.json", 1_059_962),
        ("tokenizer_2/vocab.json", 1_059_962),
        ("unet/config.json", 1_680),
        ("unet/diffusion_pytorch_model.safetensors", 10_270_077_736),
        ("vae/config.json", 642),
        ("vae/diffusion_pytorch_model.safetensors", 334_643_268),
    ];
    const SDXL: &str = "stabilityai/stable-diffusion-xl-base-1.0";
    let tuned = repo(
        model(
            "acme/Fine-XL",
            Some("text-to-image"),
            "openrail++",
            false,
            // Named twice (the card's case differs), and an odd entry that is not a repository id.
            &[
                SDXL,
                "StabilityAI/Stable-Diffusion-XL-Base-1.0",
                "not a repo",
            ],
        ),
        files,
    );
    let g = generated::build(&tuned, &index, &[]).unwrap();
    family::check(&g.family, &g.family.id).unwrap();
    let support = g.family.addons.clone().unwrap();
    assert_eq!(support.base, ["acme/Fine-XL", SDXL], "{support:?}");
    let lora: ovs_core::models::addons::Addon = serde_json::from_value(json!({
        "id": "hf--x--sdxl-style", "name": "SDXL style", "kind": "lora", "base": [SDXL],
        "source": "huggingface", "files": [], "licence": "mit"
    }))
    .unwrap();
    assert_eq!(ovs_core::models::addons::fits(&lora, &support), Ok(()));
    // A repository whose card names no base takes its own add-ons only.
    let g = generated::build(&wan(), &wan_index(), &[]).unwrap();
    assert_eq!(g.family.addons.unwrap().base, [WAN]);
}

/// I1: a card can list many base models (merges list 5 to 15). A family keeps its own repository and at most the first
/// three of them, in the card's order: each base is another search every time the store opens.
#[test]
fn a_family_keeps_at_most_three_card_bases() {
    let bases: Vec<String> = (0..10).map(|i| format!("org/base-{i}")).collect();
    let refs: Vec<&str> = bases.iter().map(String::as_str).collect();
    let g = generated::build(
        &repo(
            model(WAN, Some("text-to-video"), "apache-2.0", false, &refs),
            WAN_FILES,
        ),
        &wan_index(),
        &[],
    )
    .unwrap();
    assert_eq!(
        g.family.addons.unwrap().base,
        [WAN, "org/base-0", "org/base-1", "org/base-2"]
    );
}
