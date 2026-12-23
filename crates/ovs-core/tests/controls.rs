//! Control kinds (stage 2d, Task 1, Decisions 1, 2 and 6): the shipped detector recipes, and which add-on serves
//! which kind of control picture.
use crate::common;

use std::path::PathBuf;

use common::{Tmp, repo_root};
use ovs_core::controls::{ControlKind, default_settings, detectors, guide_addon, mode_for, serves};
use ovs_core::models::Models;
use ovs_core::models::addons::Addon;
use ovs_core::models::family::Family;
use ovs_core::models::recipe::{is_commit, load_recipes};
use serde_json::{Value, json};

const KINDS: [ControlKind; 6] = [
    ControlKind::Pose,
    ControlKind::Depth,
    ControlKind::Edges,
    ControlKind::Softedge,
    ControlKind::Normal,
    ControlKind::Reference,
];

fn models(tmp: &Tmp) -> Models {
    crate::common::models(
        repo_root().join("recipes"),
        PathBuf::from("engine"),
        tmp.path().join("홈 home"),
        ovs_core::process::real_spawner(),
        std::sync::Arc::new(Offline),
        None,
    )
    .with_families_dir(tmp.path().join("families"))
    .with_addons_dir(repo_root().join("addons"))
}

fn verified(m: &Models, id: &str) -> Addon {
    m.verified_addons()
        .into_iter()
        .find(|a| a.id == id)
        .unwrap_or_else(|| panic!("{id} is not shipped"))
}

fn install(m: &Models, a: &Addon) {
    let dir = m.paths.addons().join(&a.id);
    std::fs::create_dir_all(&dir).unwrap();
    let mut v: Value = serde_json::to_value(a).unwrap();
    v["installedAt"] = json!(1);
    std::fs::write(dir.join("addon.json"), v.to_string()).unwrap();
}

fn sdxl() -> Family {
    serde_json::from_value(json!({
        "id": "sdxl", "name": "SDXL", "parts": {},
        "pipeline": "diffusers:StableDiffusionXLPipeline",
        "addons": {"base": ["stabilityai/stable-diffusion-xl-base-1.0"], "controlnet": true, "ipadapter": true, "lora": true}
    }))
    .unwrap()
}

#[test]
fn the_detector_recipes_ship_verified_and_pinned() {
    let (list, errors) = load_recipes(&repo_root().join("recipes"));
    assert!(errors.is_empty(), "{errors:?}");
    let get = |id: &str| {
        list.iter()
            .find(|r| r.id == id)
            .unwrap_or_else(|| panic!("{id}"))
    };
    // (id, runner, commercial, licence, [(repo, files)])
    type Case<'a> = (
        &'a str,
        &'a str,
        bool,
        &'a str,
        Vec<(&'a str, Vec<&'a str>)>,
    );
    let cases: [Case; 3] = [
        (
            "vitpose",
            "pose",
            true,
            "Apache-2.0",
            vec![
                (
                    "usyd-community/vitpose-base-simple",
                    vec![
                        "config.json",
                        "model.safetensors",
                        "preprocessor_config.json",
                    ],
                ),
                (
                    "PekingU/rtdetr_r50vd",
                    vec![
                        "config.json",
                        "model.safetensors",
                        "preprocessor_config.json",
                    ],
                ),
            ],
        ),
        (
            "dwpose",
            "pose-dw",
            false,
            "apache-2.0 (weights); COCO-WholeBody CC BY-NC data",
            vec![("yzd-v/DWPose", vec!["dw-ll_ucoco_384.onnx", "yolox_l.onnx"])],
        ),
        (
            "depth-anything-v2-small",
            "depth",
            true,
            "Apache-2.0",
            vec![(
                "depth-anything/Depth-Anything-V2-Small-hf",
                vec![
                    "config.json",
                    "model.safetensors",
                    "preprocessor_config.json",
                ],
            )],
        ),
    ];
    for (id, runner, commercial, licence, repos) in cases {
        let r = get(id);
        assert_eq!(r.runner.as_deref(), Some(runner), "{id}");
        assert!(
            ovs_core::models::runners::by_id(runner).is_some(),
            "{id}: runner {runner} is not in the catalog"
        );
        assert_eq!(
            (r.commercial, r.license.as_str()),
            (commercial, licence),
            "{id}"
        );
        assert!(r.reviewed && r.python.torch && !r.remote_code, "{id}");
        assert!(r.vram_gb > 0.0 && r.disk_gb > 0.0, "{id}");
        assert!(
            r.guide.as_deref().unwrap_or_default().contains("https://"),
            "{id}"
        );
        assert!(
            r.summary_ko
                .as_deref()
                .unwrap_or_default()
                .chars()
                .any(|c| ('가'..='힣').contains(&c))
        );
        assert_eq!(r.files.len(), repos.len(), "{id}");
        for (f, (repo, allow)) in r.files.iter().zip(repos) {
            assert_eq!(f.repo, repo, "{id}");
            assert!(
                is_commit(f.revision.as_deref().unwrap_or("")),
                "{id}: {repo}"
            );
            assert_eq!(f.allow, allow, "{id}: {repo}");
            assert!(!f.gated);
        }
        // The runner loads the first repository at its pinned commit.
        assert_eq!(r.repo.as_deref(), Some(r.files[0].repo.as_str()), "{id}");
        assert_eq!(r.revision, r.files[0].revision, "{id}");
        assert!(r.output == "pose" || r.output == "depth", "{id}");
    }
    let dw = get("dwpose");
    assert!(
        dw.license_name
            .as_deref()
            .unwrap_or_default()
            .contains("COCO-WholeBody")
    );
    assert!(
        get("dwpose")
            .python
            .packages
            .iter()
            .any(|p| p == "onnxruntime-gpu")
    );
    for id in ["vitpose", "depth-anything-v2-small"] {
        let p = &get(id).python.packages;
        assert!(!p.iter().any(|x| x.starts_with("onnxruntime")), "{id}");
        assert!(p.iter().any(|x| x == "transformers>=5"), "{id}");
    }
    // Live check L1: transformers' ViTPose image processor needs scipy (BSD-3-Clause) and fails without it.
    let vit = get("vitpose");
    assert!(vit.python.packages.iter().any(|p| p == "scipy"), "{vit:?}");
    let guide = vit.guide.clone().unwrap_or_default();
    assert!(guide.contains("scipy (BSD-3-Clause)"), "{guide}");
}

#[test]
fn kinds_and_detectors() {
    assert_eq!(
        serde_json::to_value(ControlKind::Softedge).unwrap(),
        "softedge"
    );
    assert_eq!(
        serde_json::from_value::<ControlKind>(json!("reference")).unwrap(),
        ControlKind::Reference
    );
    assert_eq!(detectors(ControlKind::Pose), &["vitpose", "dwpose"]);
    assert_eq!(detectors(ControlKind::Depth), &["depth-anything-v2-small"]);
    assert_eq!(detectors(ControlKind::Normal), &["depth-anything-v2-small"]);
    for k in [
        ControlKind::Edges,
        ControlKind::Softedge,
        ControlKind::Reference,
    ] {
        assert!(detectors(k).is_empty(), "{k:?}");
    }
    assert_eq!(
        default_settings(ControlKind::Edges),
        json!({"low": 100, "high": 200})
    );
    assert_eq!(
        default_settings(ControlKind::Softedge),
        json!({"strength": 0.5})
    );
    for k in [
        ControlKind::Pose,
        ControlKind::Depth,
        ControlKind::Normal,
        ControlKind::Reference,
    ] {
        assert_eq!(default_settings(k), json!({}), "{k:?}");
    }
    // Every detector is a shipped recipe.
    let (list, _) = load_recipes(&repo_root().join("recipes"));
    for k in KINDS {
        for d in detectors(k) {
            assert!(list.iter().any(|r| r.id == *d), "{d}");
        }
    }
}

/// Every shipped ControlNet and IP-Adapter, against every kind (Decision 6).
#[test]
fn which_shipped_add_on_serves_which_kind() {
    let tmp = Tmp::new("ovs-controls-");
    let m = models(&tmp);
    use ControlKind::*;
    let table: [(&str, &[ControlKind]); 5] = [
        // Union with modes: openpose, depth, scribble, canny, normal, segment.
        (
            "hf--xinsir--controlnet-union-sdxl-1.0",
            &[Pose, Depth, Softedge, Edges, Normal],
        ),
        ("hf--diffusers--controlnet-canny-sdxl-1.0", &[Edges]),
        ("hf--diffusers--controlnet-depth-sdxl-1.0", &[Depth]),
        // Union without modes (Qwen).
        (
            "hf--instantx--qwen-image-controlnet-union",
            &[Pose, Depth, Edges, Softedge],
        ),
        ("hf--h94--ip-adapter--ip-adapter_sdxl", &[Reference]),
    ];
    for (id, kinds) in table {
        let a = verified(&m, id);
        for k in KINDS {
            assert_eq!(serves(&a, k), kinds.contains(&k), "{id} x {k:?}");
        }
    }
    // A union-class ControlNet that names no modes serves nothing: generate refuses it (addonMode).
    let mut bare = verified(&m, "hf--xinsir--controlnet-union-sdxl-1.0");
    bare.modes = None;
    for k in KINDS {
        assert!(!serves(&bare, k), "union class without modes x {k:?}");
    }
    bare.modes = Some(vec![]);
    assert!(!serves(&bare, Pose));
    // A LoRA serves nothing.
    let lora = verified(&m, "hf--nerijs--pixel-art-xl");
    for k in KINDS {
        assert!(!serves(&lora, k), "{k:?}");
    }
}

#[test]
fn mode_for_is_the_entrys_own_name() {
    let tmp = Tmp::new("ovs-controls-");
    let m = models(&tmp);
    use ControlKind::*;
    let u = verified(&m, "hf--xinsir--controlnet-union-sdxl-1.0");
    for (k, mode) in [
        (Pose, Some("openpose")),
        (Depth, Some("depth")),
        (Edges, Some("canny")),
        (Softedge, Some("scribble")),
        (Normal, Some("normal")),
        (Reference, None),
    ] {
        assert_eq!(mode_for(&u, k).as_deref(), mode, "{k:?}");
    }
    // An entry's own spelling is returned, whatever the case.
    let mut odd = u.clone();
    odd.modes = Some(vec!["Soft Edge".into(), "Pose".into(), "Canny".into()]);
    assert_eq!(mode_for(&odd, Softedge).as_deref(), Some("Soft Edge"));
    assert_eq!(mode_for(&odd, Pose).as_deref(), Some("Pose"));
    assert_eq!(mode_for(&odd, Depth), None);
    assert!(!serves(&odd, Depth));
    // No modes, no mode name.
    for id in [
        "hf--diffusers--controlnet-canny-sdxl-1.0",
        "hf--instantx--qwen-image-controlnet-union",
        "hf--h94--ip-adapter--ip-adapter_sdxl",
    ] {
        for k in KINDS {
            assert_eq!(mode_for(&verified(&m, id), k), None, "{id} x {k:?}");
        }
    }
}

#[test]
fn guide_addon_prefers_verified_then_installed_order() {
    let tmp = Tmp::new("ovs-controls-");
    let m = models(&tmp);
    let fam = sdxl();
    // Nothing installed: nothing.
    assert!(guide_addon(&m, &fam, ControlKind::Depth).is_none());
    // The union does not serve a kind it has no mode for, and an IP-Adapter serves only the reference.
    install(&m, &verified(&m, "hf--xinsir--controlnet-union-sdxl-1.0"));
    install(&m, &verified(&m, "hf--h94--ip-adapter--ip-adapter_sdxl"));
    assert_eq!(
        guide_addon(&m, &fam, ControlKind::Pose).unwrap().id,
        "hf--xinsir--controlnet-union-sdxl-1.0"
    );
    assert_eq!(
        guide_addon(&m, &fam, ControlKind::Reference).unwrap().id,
        "hf--h94--ip-adapter--ip-adapter_sdxl"
    );
    // A user's own ControlNet that also serves depth sorts before ("hf--a"), but the verified one wins.
    let mut own = verified(&m, "hf--diffusers--controlnet-depth-sdxl-1.0");
    own.id = "hf--a--depth-net".into();
    own.source = ovs_core::models::addons::AddonSource::Huggingface;
    own.name = "Own depth".into();
    install(&m, &own);
    install(
        &m,
        &verified(&m, "hf--diffusers--controlnet-depth-sdxl-1.0"),
    );
    assert_eq!(
        guide_addon(&m, &fam, ControlKind::Depth).unwrap().id,
        "hf--diffusers--controlnet-depth-sdxl-1.0"
    );
    // Among the verified, the installed order (by id) decides.
    assert_eq!(
        guide_addon(&m, &fam, ControlKind::Edges).unwrap().id,
        "hf--xinsir--controlnet-union-sdxl-1.0"
    );
    install(
        &m,
        &verified(&m, "hf--diffusers--controlnet-canny-sdxl-1.0"),
    );
    assert_eq!(
        guide_addon(&m, &fam, ControlKind::Edges).unwrap().id,
        "hf--diffusers--controlnet-canny-sdxl-1.0"
    );
    // One made for another model does not fit.
    let qwen: Family = serde_json::from_value(json!({
        "id": "qwen", "name": "Qwen", "parts": {},
        "addons": {"base": ["Qwen/Qwen-Image"], "controlnet": true, "ipadapter": false, "lora": true}
    }))
    .unwrap();
    assert!(guide_addon(&m, &qwen, ControlKind::Pose).is_none());
    assert!(guide_addon(&m, &qwen, ControlKind::Reference).is_none());
    // A family that takes no ControlNet gets none.
    let none: Family =
        serde_json::from_value(json!({"id": "x", "name": "x", "parts": {}})).unwrap();
    assert!(guide_addon(&m, &none, ControlKind::Pose).is_none());
}

struct Offline;
impl ovs_core::agent_install::Fetch for Offline {
    fn get(&self, _url: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::Error::other("offline"))
    }
}
