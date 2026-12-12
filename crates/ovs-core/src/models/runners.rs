//! Generic runners: one adapter per **kind** of model, so a Hugging Face model of a supported kind runs without a
//! hand-written recipe (spec: model store). The engine side is `engine/ovs_engine/runners/<id>.py`.
//!
//! A runner is picked from the model's pipeline tag, library and files. It also decides which files to download (an
//! exact list: repositories often carry ONNX, `.bin`, `.pt` or fp32 copies OVS does not need) and estimates the GPU
//! memory from the weights it keeps.
use serde_json::{Value, json};

use super::recipe::Input;

pub struct Runner {
    pub id: &'static str,
    /// What it makes (`image`, `mask`, `matte`, `depth`, `captions`), as the store groups it.
    pub kind: &'static str,
    pub capabilities: &'static [&'static str],
    /// Hugging Face pipeline tags it runs.
    pub tags: &'static [&'static str],
    /// The Hugging Face tag that finds its models when searching by what they do. Empty: none (a runner only OVS's
    /// own recipes use).
    pub search: &'static str,
    /// Words people type for what it does (English and Korean), lowercase.
    pub words: &'static [&'static str],
    /// Libraries it runs (`None` in the model's metadata is accepted only when `needs` is met).
    pub libraries: &'static [&'static str],
    pub output: &'static str,
    /// GPU memory per byte of weights kept (activations and working memory on top).
    pub vram_factor: f64,
    /// Python packages on top of PyTorch and huggingface_hub.
    pub packages: &'static [&'static str],
    inputs: fn() -> Value,
}

impl Runner {
    pub fn inputs(&self) -> Vec<Input> {
        serde_json::from_value((self.inputs)()).unwrap_or_default()
    }
}

const ASSET_IMAGE_OR_VIDEO: fn() -> Value = || json!([{ "id": "source", "type": "asset", "label": "Image or video", "required": true, "accepts": ["image", "video"] }]);

pub static RUNNERS: &[Runner] = &[
    Runner {
        id: "diffusers-text-to-image",
        kind: "image",
        capabilities: &["text-to-image"],
        tags: &["text-to-image"],
        search: "text-to-image",
        words: &["text-to-image", "image generation", "이미지 생성"],
        libraries: &["diffusers"],
        output: "image",
        vram_factor: 1.3,
        packages: &[
            "diffusers>=0.43",
            "transformers>=5",
            "accelerate>=1.16",
            "sentencepiece",
            "protobuf",
            "pillow",
        ],
        inputs: || {
            json!([
                { "id": "prompt", "type": "text", "label": "Prompt", "required": true },
                { "id": "aspect", "type": "choice", "label": "Shape", "options": ["16:9", "9:16", "1:1"], "default": "16:9" },
                { "id": "steps", "type": "integer", "label": "Steps", "min": 1, "max": 50, "default": 25 },
                { "id": "seed", "type": "integer", "label": "Seed", "min": 0, "max": 2147483647u32 }
            ])
        },
    },
    Runner {
        id: "sam-mask",
        kind: "mask",
        capabilities: &["segment"],
        tags: &["mask-generation"],
        search: "mask-generation",
        words: &["mask", "segment", "rotoscop", "마스크", "분할", "로토"],
        libraries: &["transformers"],
        output: "mask",
        vram_factor: 1.5,
        packages: &["transformers>=5", "accelerate>=1.16", "pillow", "numpy"],
        inputs: || {
            json!([
                { "id": "source", "type": "asset", "label": "Image or video", "required": true, "accepts": ["image", "video"] },
                { "id": "box", "type": "text", "label": "Box", "hint": "x,y,w,h from 0 to 1 (left, top, width, height)" },
                { "id": "points", "type": "text", "label": "Points", "hint": "x,y pairs from 0 to 1, separated by ;" },
                { "id": "atSec", "type": "number", "label": "At (seconds)", "min": 0, "default": 0 }
            ])
        },
    },
    Runner {
        id: "matte",
        kind: "matte",
        capabilities: &["matte", "remove-background"],
        tags: &["image-segmentation", "background-removal"],
        search: "background-removal",
        words: &["background", "matte", "cutout", "cut out", "배경", "누끼"],
        libraries: &["transformers", "birefnet"],
        output: "matte",
        vram_factor: 1.5,
        packages: &[
            "transformers>=5",
            "accelerate>=1.16",
            "timm",
            "einops",
            "kornia",
            "pillow",
            "numpy",
        ],
        inputs: ASSET_IMAGE_OR_VIDEO,
    },
    Runner {
        id: "depth",
        kind: "depth",
        capabilities: &["depth"],
        tags: &["depth-estimation"],
        search: "depth-estimation",
        words: &["depth", "깊이", "뎁스"],
        libraries: &["transformers"],
        output: "depth",
        vram_factor: 1.5,
        packages: &["transformers>=5", "accelerate>=1.16", "pillow", "numpy"],
        inputs: ASSET_IMAGE_OR_VIDEO,
    },
    Runner {
        id: "pose",
        kind: "pose",
        capabilities: &["pose"],
        // Not a Hugging Face pipeline: only OVS's own recipes (vitpose) use it.
        tags: &[],
        // No Hugging Face search: keypoint models there have no runner (the store would list what cannot run).
        search: "",
        words: &[
            "keypoint",
            "skeleton",
            "body pose",
            "human pose",
            "포즈",
            // Not "자세" alone: it is in "자세히" (in detail).
            "자세 감지",
            "자세 인식",
        ],
        libraries: &[],
        output: "pose",
        vram_factor: 1.5,
        packages: &["transformers>=5", "accelerate>=1.16", "pillow", "numpy"],
        inputs: || {
            json!([
                { "id": "source", "type": "asset", "label": "Image or video", "required": true, "accepts": ["image", "video"] },
                { "id": "atSec", "type": "number", "label": "At (seconds)", "min": 0, "default": 0 }
            ])
        },
    },
    Runner {
        id: "pose-dw",
        kind: "pose",
        capabilities: &["pose-whole-body"],
        // Not a Hugging Face pipeline: only OVS's own recipes (dwpose) use it.
        tags: &[],
        search: "",
        words: &[],
        libraries: &[],
        output: "pose",
        vram_factor: 1.5,
        packages: &["onnxruntime-gpu", "pillow", "numpy"],
        inputs: || {
            json!([
                { "id": "source", "type": "asset", "label": "Image or video", "required": true, "accepts": ["image", "video"] },
                { "id": "atSec", "type": "number", "label": "At (seconds)", "min": 0, "default": 0 }
            ])
        },
    },
    Runner {
        id: "detect",
        kind: "objects",
        capabilities: &["detect"],
        tags: &["zero-shot-object-detection"],
        search: "zero-shot-object-detection",
        words: &["find", "detect", "locate", "찾기", "찾아"],
        libraries: &["transformers"],
        output: "objects",
        vram_factor: 1.5,
        packages: &["transformers>=5", "accelerate>=1.16", "pillow", "numpy"],
        inputs: || {
            json!([
                { "id": "source", "type": "asset", "label": "Image or video", "required": true, "accepts": ["image", "video"] },
                { "id": "query", "type": "text", "label": "What to find", "required": true, "hint": "English words, e.g. \"trash can\"" },
                { "id": "atSec", "type": "number", "label": "At (seconds)", "min": 0, "default": 0 }
            ])
        },
    },
    Runner {
        id: "asr",
        kind: "captions",
        capabilities: &["speech-to-text", "captions"],
        tags: &["automatic-speech-recognition"],
        search: "automatic-speech-recognition",
        words: &["caption", "subtitle", "transcri", "speech", "자막", "음성"],
        libraries: &["transformers"],
        output: "captions",
        vram_factor: 1.4,
        packages: &["transformers>=5", "accelerate>=1.16", "numpy"],
        inputs: || {
            json!([
                { "id": "audio", "type": "asset", "label": "Speech from", "required": true, "accepts": ["audio", "video"] },
                { "id": "language", "type": "choice", "label": "Language", "options": ["auto", "ko", "en", "ja", "zh", "es", "fr", "de"], "default": "auto" }
            ])
        },
    },
    Runner {
        id: "inpaint",
        kind: "inpaint",
        capabilities: &["inpaint"],
        // Not a Hugging Face pipeline: only OVS's own recipe (big-lama) uses it.
        tags: &[],
        search: "image-to-image",
        words: &["remove object", "erase", "inpaint", "지우기", "지워"],
        libraries: &[],
        output: "video",
        vram_factor: 2.0,
        packages: &["pillow", "numpy"],
        inputs: || {
            json!([
                { "id": "source", "type": "asset", "label": "Image or video", "required": true, "accepts": ["image", "video"] },
                { "id": "mask", "type": "asset", "label": "Mask", "required": true, "accepts": ["image", "video"] }
            ])
        },
    },
];

pub fn by_id(id: &str) -> Option<&'static Runner> {
    RUNNERS.iter().find(|r| r.id == id)
}

/// A runner for a capability (`segment`, `depth`, …), for searches by what a model does.
pub fn for_capability(cap: &str) -> Option<&'static Runner> {
    RUNNERS
        .iter()
        .find(|r| r.capabilities.contains(&cap) || r.kind == cap)
}

/// The runner whose words appear in what someone typed ("remove background" → matte), for searches in plain words.
pub fn for_words(text: &str) -> Option<&'static Runner> {
    let t = text.to_lowercase();
    RUNNERS
        .iter()
        .find(|r| r.words.iter().any(|w| t.contains(w)))
}

fn top_level(f: &str) -> bool {
    !f.contains('/')
}

/// The repository ships Python code that has to run to use the model (a top-level `.py`).
pub fn needs_remote_code(files: &[String]) -> bool {
    files.iter().any(|f| top_level(f) && f.ends_with(".py"))
}

/// The exact files to download for `r`, or `None` when the repository is not in a layout the runner loads
/// (e.g. only `.bin` / `.ckpt` weights, or a single-file checkpoint without `model_index.json`).
pub fn select_files(r: &Runner, files: &[String]) -> Option<Vec<String>> {
    let pick = |f: &&String| -> bool {
        if r.id == "diffusers-text-to-image" {
            let Some((dir, name)) = f.split_once('/') else {
                return f.as_str() == "model_index.json";
            };
            if dir.contains('/') || name.contains('/') {
                return false;
            }
            name.ends_with(".json")
                || name.ends_with(".txt")
                || name.ends_with(".model")
                || name.ends_with(".safetensors")
        } else {
            top_level(f)
                && (f.ends_with(".json")
                    || f.ends_with(".txt")
                    || f.ends_with(".model")
                    || f.ends_with(".safetensors")
                    || f.ends_with(".py") && !f.starts_with("handler") && !f.starts_with("example"))
        }
    };
    let mut out: Vec<String> = files.iter().filter(pick).cloned().collect();
    if r.id == "diffusers-text-to-image" {
        if !out.iter().any(|f| f == "model_index.json") {
            return None;
        }
        // Prefer the fp16 copies when a component has them (half the download, what OVS loads anyway).
        let fp16_dirs: Vec<String> = out
            .iter()
            .filter(|f| f.ends_with(".fp16.safetensors"))
            .filter_map(|f| f.split_once('/').map(|(d, _)| d.to_string()))
            .collect();
        out.retain(|f| match f.split_once('/') {
            Some((d, n)) if n.ends_with(".safetensors") && fp16_dirs.iter().any(|x| x == d) => {
                n.ends_with(".fp16.safetensors")
            }
            Some((_, n)) if n.ends_with(".safetensors") => !n.contains(".fp16."),
            _ => true,
        });
    } else if !out.iter().any(|f| f == "config.json") {
        return None;
    }
    if !out.iter().any(|f| f.ends_with(".safetensors")) {
        return None;
    }
    Some(out)
}

/// The runner for a model: its pipeline tag and library match one, and its files are in a layout that runner loads.
pub fn runner_for(tag: &str, library: Option<&str>, files: &[String]) -> Option<&'static Runner> {
    RUNNERS.iter().find(|r| {
        r.tags.contains(&tag)
            && library.is_none_or(|l| r.libraries.contains(&l))
            && select_files(r, files).is_some()
    })
}

/// GPU memory a runner needs for `weights_bytes` of kept weights, in GB (one decimal).
pub fn vram_estimate(r: &Runner, weights_bytes: u64) -> f64 {
    (weights_bytes as f64 / 1e9 * r.vram_factor * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn detect_runner_picks_grounding_dino() {
        let gd = v(&[
            "config.json",
            "model.safetensors",
            "preprocessor_config.json",
            "special_tokens_map.json",
            "tokenizer.json",
            "tokenizer_config.json",
            "vocab.txt",
            "pytorch_model.bin",
        ]);
        let r = runner_for("zero-shot-object-detection", Some("transformers"), &gd).unwrap();
        assert_eq!(
            (r.id, r.kind, r.search),
            ("detect", "objects", "zero-shot-object-detection")
        );
        assert!(
            !select_files(r, &gd)
                .unwrap()
                .contains(&"pytorch_model.bin".to_string())
        );
        assert_eq!(for_words("find the dog").unwrap().id, "detect");
        assert_eq!(for_capability("detect").unwrap().id, "detect");
        let inputs = r.inputs();
        let ids: Vec<&str> = inputs.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["source", "query", "atSec"]);
    }

    #[test]
    fn picks_runner_by_tag_and_library() {
        let sam = v(&[
            "config.json",
            "model.safetensors",
            "preprocessor_config.json",
            "sam2.1_hiera_large.pt",
            "sam2.1_hiera_l.yaml",
        ]);
        let r = runner_for("mask-generation", Some("transformers"), &sam).unwrap();
        assert_eq!(r.id, "sam-mask");
        assert_eq!(
            select_files(r, &sam).unwrap(),
            v(&[
                "config.json",
                "model.safetensors",
                "preprocessor_config.json"
            ])
        );
        let sdxl = v(&[
            "model_index.json",
            "sd_xl_turbo_1.0.safetensors",
            "scheduler/scheduler_config.json",
            "text_encoder/config.json",
            "text_encoder/model.safetensors",
            "text_encoder/model.fp16.safetensors",
            "text_encoder/model.onnx",
            "unet/config.json",
            "unet/diffusion_pytorch_model.safetensors",
        ]);
        let r = runner_for("text-to-image", Some("diffusers"), &sdxl).unwrap();
        assert_eq!(r.id, "diffusers-text-to-image");
        assert_eq!(
            select_files(r, &sdxl).unwrap(),
            v(&[
                "model_index.json",
                "scheduler/scheduler_config.json",
                "text_encoder/config.json",
                "text_encoder/model.fp16.safetensors",
                "unet/config.json",
                "unet/diffusion_pytorch_model.safetensors"
            ])
        );
        assert_eq!(
            runner_for(
                "depth-estimation",
                Some("transformers"),
                &v(&["config.json", "model.safetensors"])
            )
            .unwrap()
            .id,
            "depth"
        );
        assert!(
            runner_for(
                "text-generation",
                Some("transformers"),
                &v(&["config.json", "model.safetensors"])
            )
            .is_none()
        );
    }

    #[test]
    fn models_with_their_own_code_go_to_the_runner_and_say_so() {
        let birefnet = v(&[
            "BiRefNet_config.py",
            "birefnet.py",
            "config.json",
            "handler.py",
            "model.safetensors",
            "requirements.txt",
        ]);
        let r = runner_for("image-segmentation", Some("birefnet"), &birefnet).unwrap();
        assert_eq!(r.id, "matte");
        assert!(needs_remote_code(&birefnet));
        assert_eq!(
            select_files(r, &birefnet).unwrap(),
            v(&[
                "BiRefNet_config.py",
                "birefnet.py",
                "config.json",
                "model.safetensors",
                "requirements.txt"
            ])
        );
        assert!(!needs_remote_code(&v(&[
            "config.json",
            "model.safetensors"
        ])));
    }

    #[test]
    fn needs_known_layout() {
        assert!(
            runner_for(
                "mask-generation",
                Some("transformers"),
                &v(&["config.json", "pytorch_model.bin"])
            )
            .is_none()
        );
        assert!(
            runner_for(
                "text-to-image",
                Some("diffusers"),
                &v(&["flux1-schnell.safetensors", "ae.safetensors"])
            )
            .is_none()
        );
        assert!(runner_for("depth-estimation", None, &v(&["model.safetensors"])).is_none());
    }

    #[test]
    fn estimates_vram() {
        assert_eq!(
            vram_estimate(by_id("diffusers-text-to-image").unwrap(), 10_000_000_000),
            13.0
        );
        assert_eq!(vram_estimate(by_id("depth").unwrap(), 100_000_000), 0.2);
    }

    #[test]
    fn every_runner_has_a_form() {
        for r in RUNNERS {
            assert!(!r.inputs().is_empty(), "{}", r.id);
        }
        assert_eq!(for_capability("segment").unwrap().id, "sam-mask");
        assert_eq!(for_capability("remove-background").unwrap().id, "matte");
        // Words people type find the runner, in English and Korean.
        assert_eq!(for_words("background").unwrap().id, "matte");
        assert_eq!(for_words("배경 제거").unwrap().id, "matte");
        assert_eq!(for_words("Depth").unwrap().id, "depth");
        assert_eq!(for_words("mask").unwrap().id, "sam-mask");
        assert!(for_words("wan").is_none());
        assert_eq!(by_id("matte").unwrap().search, "background-removal");
    }

    /// Final review M4: the pose runners run only OVS's own recipes, so they search Hugging Face for nothing, and a
    /// Korean query with "자세히" (in detail) is not a pose search.
    #[test]
    fn pose_runners_bring_no_hugging_face_search() {
        for id in ["pose", "pose-dw"] {
            assert_eq!(by_id(id).unwrap().search, "", "{id}");
        }
        assert!(for_words("자세히 알려줘").is_none());
        assert_eq!(for_words("포즈 감지").unwrap().id, "pose");
        assert_eq!(for_words("자세 감지").unwrap().id, "pose");
    }
}
