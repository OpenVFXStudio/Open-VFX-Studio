//! Which add-on serves each guide kind for a model (stage 2d, Decision 6; Task 5 review M1):
//! `GET /api/controls/guides?model=<id>` answers it from `controls::guide_addon` / `mode_for`, so the studio holds no
//! copy of the rule. Kinds with no installed add-on name the verified one to install, when there is one.
use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::*;
use ovs_core::models::Models;
use ovs_core::models::addons::Addon;
use serde_json::{Value, json};

struct NoFetch;
impl ovs_core::agent_install::Fetch for NoFetch {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::Error::other(format!("no network in tests: {url}")))
    }
}

const SDXL_BASE: &str = "stabilityai/stable-diffusion-xl-base-1.0";

/// A family model `sdxl` (SDXL's pipeline and base) and `zimg` (the shipped Z-Image Turbo, which takes no ControlNet),
/// made from the shipped Z-Image files.
fn recipes_and_families(root: &Path) -> (PathBuf, PathBuf) {
    let recipes = root.join("recipes");
    let families = root.join("families");
    let zr: Value = serde_json::from_str(
        &std::fs::read_to_string(
            repo_root().join("crates/ovs-core/tests/fixtures/z-image-turbo/recipe.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let zf: Value = serde_json::from_str(
        &std::fs::read_to_string(
            repo_root().join("crates/ovs-core/tests/fixtures/z-image-turbo/family.json"),
        )
        .unwrap(),
    )
    .unwrap();
    for (id, family) in [("sdxl", "sdxl"), ("zimg", "z-image-turbo")] {
        let mut r = zr.clone();
        r["id"] = json!(id);
        r["name"] = json!(id);
        r["family"] = json!(family);
        std::fs::create_dir_all(recipes.join(id)).unwrap();
        std::fs::write(recipes.join(id).join("recipe.json"), r.to_string()).unwrap();
    }
    let mut f = zf.clone();
    f["id"] = json!("sdxl");
    f["name"] = json!("SDXL");
    f["pipeline"] = json!("diffusers:StableDiffusionXLPipeline");
    f["addons"] = json!({"base": [SDXL_BASE], "lora": true, "controlnet": true, "ipadapter": true});
    std::fs::create_dir_all(families.join("sdxl")).unwrap();
    std::fs::write(families.join("sdxl/family.json"), f.to_string()).unwrap();
    std::fs::create_dir_all(families.join("z-image-turbo")).unwrap();
    std::fs::write(families.join("z-image-turbo/family.json"), zf.to_string()).unwrap();
    (recipes, families)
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

async fn boot() -> (Core, Arc<Models>, Tmp) {
    let tmp = Tmp::new("ovs-guides-");
    let (recipes, families) = recipes_and_families(tmp.path());
    let home = Tmp::new("ovs-home-");
    let models = Arc::new(
        crate::common::models(
            recipes,
            PathBuf::from("engine"),
            home.path().to_path_buf(),
            ovs_core::process::real_spawner(),
            Arc::new(NoFetch),
            None,
        )
        .with_families_dir(families)
        .with_addons_dir(repo_root().join("addons")),
    );
    let core = Core::boot_with(Boot {
        home: Some(home),
        models: Some(models.clone()),
        ..Default::default()
    })
    .await;
    (core, models, tmp)
}

#[tokio::test(flavor = "multi_thread")]
async fn each_kind_names_its_add_on_or_the_verified_one_to_install() {
    let (core, m, _tmp) = boot().await;
    // Nothing installed: every kind is null, and names what to install.
    let r = core.get("/api/controls/guides?model=sdxl").await;
    assert_eq!(r.status, 200, "{}", r.text());
    let g = r.json();
    for k in ["pose", "depth", "edges", "softedge", "normal", "reference"] {
        assert!(g[k].is_null(), "{k}: {g}");
    }
    // The verified union serves pose (and depth, edges, soft edges, normals); the depth ControlNet sorts first by id.
    assert_eq!(
        g["install"]["pose"]["id"], "hf--xinsir--controlnet-union-sdxl-1.0",
        "{g}"
    );
    assert_eq!(
        g["install"]["pose"]["repo"], "xinsir/controlnet-union-sdxl-1.0",
        "{g}"
    );
    assert!(g["install"]["pose"]["name"].is_string(), "{g}");
    assert_eq!(
        g["install"]["reference"]["id"], "hf--h94--ip-adapter--ip-adapter_sdxl",
        "{g}"
    );

    install(&m, &verified(&m, "hf--xinsir--controlnet-union-sdxl-1.0"));
    install(&m, &verified(&m, "hf--h94--ip-adapter--ip-adapter_sdxl"));
    let g = core.get("/api/controls/guides?model=sdxl").await.json();
    assert_eq!(
        g["pose"]["addon"], "hf--xinsir--controlnet-union-sdxl-1.0",
        "{g}"
    );
    assert_eq!(g["pose"]["mode"], "openpose", "{g}");
    assert_eq!(g["pose"]["kind"], "controlnet", "{g}");
    assert!(
        g["pose"]["name"].is_string() && g["pose"]["label"]["use"].is_string(),
        "{g}"
    );
    assert_eq!(g["softedge"]["mode"], "scribble", "{g}");
    assert_eq!(
        g["reference"]["addon"], "hf--h94--ip-adapter--ip-adapter_sdxl",
        "{g}"
    );
    assert_eq!(g["reference"]["kind"], "ipadapter", "{g}");
    assert!(g["reference"].get("mode").is_none(), "{g}");
    assert!(
        g["install"].get("pose").is_none(),
        "nothing to install for a served kind: {g}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_controlnet_that_cannot_pair_with_the_pipeline_is_not_offered() {
    let (core, m, _tmp) = boot().await;
    // A union ControlNet of a class OVS has no SDXL pipeline for: installed and fitting by base, but generate would
    // refuse it (addonUnpaired), so it serves nothing here.
    let mut odd = verified(&m, "hf--xinsir--controlnet-union-sdxl-1.0");
    odd.id = "hf--odd--union".into();
    odd.class = Some("FluxControlNetModel".into());
    odd.source = ovs_core::models::addons::AddonSource::Huggingface;
    install(&m, &odd);
    let r = core.get("/api/controls/guides?model=sdxl").await;
    assert_eq!(r.status, 200, "{}", r.text());
    let g = r.json();
    assert!(g["pose"].is_null(), "{g}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_takes_no_guides_has_none_and_an_unknown_model_is_not_found() {
    let (core, _m, _tmp) = boot().await;
    let g = core.get("/api/controls/guides?model=zimg").await.json();
    for k in ["pose", "depth", "edges", "softedge", "normal", "reference"] {
        assert!(g[k].is_null(), "{k}: {g}");
    }
    assert_eq!(g["install"], json!({}), "{g}");
    assert_eq!(
        core.get("/api/controls/guides?model=nope").await.status,
        404
    );
    assert_eq!(core.get("/api/controls/guides").await.status, 400);
}
