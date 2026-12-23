//! Hugging Face add-on search and cards (stage 2c, Decisions 1, 6, 7, 8, 9, 10), against recorded Hub answers
//! (`tests/fixtures/hf-addons`). Nothing here reaches the network.
use crate::common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use common::{Core, Tmp, agent, human};
use ovs_core::agent_install::Fetch;
use ovs_core::licence::Use;
use ovs_core::models::Models;
use ovs_core::models::addon_store::{self, Choice, addon_cards, choose_files, is_adult};
use ovs_core::models::addons::AddonKind;
use ovs_core::models::hub::{self, HfModel, HfRepo};
use ovs_core::settings::{Settings, save_settings};
use serde_json::{Value, json};

const BASE: &str = "stabilityai/stable-diffusion-xl-base-1.0";

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/hf-addons")
            .join(name),
    )
    .unwrap_or_else(|e| panic!("fixture {name}: {e}"))
}

fn fixture_json(name: &str) -> Value {
    serde_json::from_slice(&fixture(name)).unwrap()
}

/// Hugging Face, recorded: search pages by kind, repositories by id (any other repository is a plain one-file LoRA),
/// and any file as a few bytes. Every URL asked for is kept.
struct Hub {
    urls: Mutex<Vec<String>>,
    lora_page: Mutex<Vec<u8>>,
    image: Mutex<Vec<u8>>,
    repos_fail: Mutex<bool>,
    search_fail: Mutex<bool>,
    /// When set: each search answers this many repositories of its own (named after the base it filters by).
    distinct: Mutex<usize>,
}

impl Hub {
    fn new() -> Arc<Hub> {
        Arc::new(Hub {
            urls: Mutex::new(vec![]),
            lora_page: Mutex::new(fixture("lora-search.json")),
            image: Mutex::new(b"IMAGE".to_vec()),
            repos_fail: Mutex::new(false),
            search_fail: Mutex::new(false),
            distinct: Mutex::new(0),
        })
    }
    fn asked(&self) -> Vec<String> {
        self.urls.lock().unwrap().clone()
    }
    fn searches(&self) -> Vec<String> {
        self.asked()
            .into_iter()
            .filter(|u| u.contains("/api/models?"))
            .collect()
    }
}

fn repo_fixture_of(id: &str) -> Option<&'static str> {
    Some(match id {
        "xinsir/controlnet-union-sdxl-1.0" => "repo-xinsir.json",
        "ByteDance/SDXL-Lightning" => "repo-many-files.json",
        "diffusers/controlnet-canny-sdxl-1.0" => "repo-diffusers-canny.json",
        "Dremmar/nsfw-xl" => "repo-adult-tag.json",
        "Kakelaka/Smnth_v1_NSFW1" => "repo-nsfw-name.json",
        "lora-library/B-LoRA-teddybear" => "repo-only-bin.json",
        _ => return None,
    })
}

impl Fetch for Hub {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        self.urls.lock().unwrap().push(url.to_string());
        if url.contains("/api/models?") {
            if *self.search_fail.lock().unwrap() {
                return Err(std::io::Error::other("429 Too Many Requests"));
            }
            let n = *self.distinct.lock().unwrap();
            if n > 0 {
                let base = url
                    .split("base-")
                    .nth(1)
                    .map_or("x", |s| s.split('&').next().unwrap_or("x"));
                let page: Vec<Value> = (0..n)
                    .map(|k| json!({"id": format!("gen/b{base}-{k}"), "downloads": 1, "tags": []}))
                    .collect();
                return Ok(serde_json::to_vec(&page).unwrap());
            }
            return Ok(if url.contains("filter=controlnet") {
                fixture("controlnet-search.json")
            } else {
                self.lora_page.lock().unwrap().clone()
            });
        }
        if url.contains("/api/models/") && *self.repos_fail.lock().unwrap() {
            return Err(std::io::Error::other("429 Too Many Requests"));
        }
        if let Some(rest) = url.split("/api/models/").nth(1) {
            let id = rest.split('?').next().unwrap().replace("%2F", "/");
            if let Some(f) = repo_fixture_of(&id) {
                return Ok(fixture(f));
            }
            // Collections: one not flagged adult with an explicit file among plain ones, and one whose every file is
            // explicit. Diffusers ControlNets, except thibaud's (one bare weight file, no config.json).
            let siblings = if id == "acme/collection" {
                json!([{"rfilename": "calm-a.safetensors", "size": 10_000_000},
                       {"rfilename": "calm-b.safetensors", "size": 10_000_000},
                       {"rfilename": "poses/Lewd-pose.safetensors", "size": 10_000_000}])
            } else if id == "acme/all-spicy" {
                json!([{"rfilename": "nude-a.safetensors", "size": 10_000_000},
                       {"rfilename": "xxx-b.safetensors", "size": 10_000_000}])
            } else if !id.contains("controlnet") {
                json!([{"rfilename": "lora.safetensors", "size": 50_000_000}])
            } else if id.starts_with("thibaud/") {
                json!([{"rfilename": "OpenPoseXL2.safetensors", "size": 2_500_000_000u64}])
            } else {
                json!([{"rfilename": "config.json", "size": 1000},
                       {"rfilename": "diffusion_pytorch_model.fp16.safetensors", "size": 2_500_000_000u64}])
            };
            return Ok(serde_json::to_vec(&json!({
                "id": id, "sha": "a".repeat(40), "gated": false, "tags": [], "siblings": siblings
            }))
            .unwrap());
        }
        if url.contains("/resolve/") {
            return Ok(self.image.lock().unwrap().clone());
        }
        Err(std::io::Error::other(format!("no canned answer for {url}")))
    }
}

struct Env {
    tmp: Tmp,
    hub: Arc<Hub>,
    m: Models,
}

fn env_with(verified: &[Value]) -> Env {
    let tmp = Tmp::new("ovs-addon-store-");
    let hub = Hub::new();
    let fam = tmp.path().join("families/sdxl-test");
    std::fs::create_dir_all(&fam).unwrap();
    std::fs::write(
        fam.join("family.json"),
        json!({"id": "sdxl-test", "name": "SDXL", "parts": {"unet": {"role": "denoiser", "variants": [
                   {"id": "bf16", "precision": "bf16", "format": "safetensors",
                    "files": {"repo": BASE, "allow": ["unet/*"], "revision": "f332072aa78be7aecdf3ee76d5c247082da564a6"},
                    "vramGb": 1, "diskGb": 1}]}},
               "addons": {"base": [BASE], "lora": true, "controlnet": true, "ipadapter": true}})
        .to_string(),
    )
    .unwrap();
    let bundled = tmp.path().join("bundled addons");
    std::fs::create_dir_all(&bundled).unwrap();
    for v in verified {
        std::fs::write(
            bundled.join(format!("{}.json", v["id"].as_str().unwrap())),
            v.to_string(),
        )
        .unwrap();
    }
    let m = crate::common::models(
        tmp.path().join("recipes"),
        PathBuf::from("engine"),
        tmp.path().join("홈 home"),
        ovs_core::process::real_spawner(),
        hub.clone(),
        None,
    )
    .with_families_dir(tmp.path().join("families"))
    .with_addons_dir(bundled);
    Env { tmp, hub, m }
}

fn env() -> Env {
    env_with(&[])
}

fn show_adult(e: &Env) {
    save_settings(
        &e.tmp.path().join("홈 home"),
        &Settings {
            show_adult_addons: true,
            ..Default::default()
        },
    )
    .unwrap();
}

fn verified_pixel_art() -> Value {
    json!({
        "id": "hf--nerijs--pixel-art-xl", "name": "Pixel Art XL", "kind": "lora", "base": [BASE],
        "source": "verified", "repo": "nerijs/pixel-art-xl", "revision": "b".repeat(40),
        "files": [{"path": "files/pixel-art-xl.safetensors", "sha256": "c".repeat(64), "bytes": 170_000_000}],
        "weight": "files/pixel-art-xl.safetensors", "licence": "creativeml-openrail-m", "adult": false,
        "trigger": ["pixel art"]
    })
}

async fn hf_repo(hub: &Arc<Hub>, id: &str) -> HfRepo {
    hub::repo(hub.clone(), id).await.unwrap()
}

fn model_of(id: &str, tags: &[&str]) -> HfModel {
    HfModel {
        id: id.into(),
        pipeline_tag: None,
        library: None,
        gated: false,
        license: None,
        license_name: None,
        downloads: 0,
        likes: 0,
        last_modified: None,
        created_at: None,
        base_model: vec![],
        tags: tags.iter().map(|s| s.to_string()).collect(),
    }
}

fn ids(cards: &[addon_store::AddonCard]) -> Vec<&str> {
    cards
        .iter()
        .map(|c| c.repo.as_deref().unwrap_or(&c.id))
        .collect()
}

#[tokio::test]
async fn lora_search_uses_adapter_filter() {
    let e = env();
    let cards = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Lora), "watercolor")
        .await
        .unwrap()
        .cards;
    let s = e.hub.searches();
    assert_eq!(s.len(), 1, "{s:?}");
    assert!(
        s[0].contains("filter=base_model%3Aadapter%3Astabilityai%2Fstable-diffusion-xl-base-1.0"),
        "{}",
        s[0]
    );
    assert!(
        s[0].contains("search=watercolor") && s[0].contains("limit=20"),
        "{}",
        s[0]
    );
    assert!(!s[0].contains("filter=controlnet"));
    assert!(ids(&cards).contains(&"ostris/watercolor_style_lora_sdxl"));
    // The adapter filter also lists ControlNets: not offered as LoRAs.
    assert!(!ids(&cards).contains(&"thibaud/controlnet-openpose-sdxl-1.0"));
    assert!(cards.iter().all(|c| c.kind == AddonKind::Lora));
}

#[tokio::test]
async fn controlnet_search_adds_tag() {
    let e = env();
    let cards = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Controlnet), "")
        .await
        .unwrap()
        .cards;
    let s = e.hub.searches();
    assert_eq!(s.len(), 1, "{s:?}");
    assert!(s[0].contains("filter=base_model%3Astabilityai%2Fstable-diffusion-xl-base-1.0"));
    assert!(s[0].contains("filter=controlnet"));
    assert!(!s[0].contains("adapter"), "{}", s[0]);
    assert!(cards.iter().all(|c| c.kind == AddonKind::Controlnet));
    assert!(ids(&cards).contains(&"diffusers/controlnet-depth-sdxl-1.0"));
}

#[tokio::test]
async fn verified_first() {
    let e = env_with(&[verified_pixel_art()]);
    let cards = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Lora), "")
        .await
        .unwrap()
        .cards;
    assert!(cards[0].verified, "{:?}", cards[0]);
    assert_eq!(cards[0].id, "hf--nerijs--pixel-art-xl");
    assert_eq!(cards[0].bytes, 170_000_000);
    assert_eq!(cards[0].label.use_, Use::Commercial);
    // Once only: the search result of the same repository is left out.
    assert_eq!(
        cards
            .iter()
            .filter(|c| c.repo.as_deref() == Some("nerijs/pixel-art-xl"))
            .count(),
        1
    );
    assert!(cards.iter().skip(1).all(|c| !c.verified));
    assert!(cards.len() > 1);
}

#[tokio::test]
async fn adult_hidden_by_default() {
    let e = env();
    let cards = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Lora), "")
        .await
        .unwrap()
        .cards;
    assert!(!ids(&cards).contains(&"Dremmar/nsfw-xl"));
    assert!(cards.iter().all(|c| !c.adult));
}

#[tokio::test]
async fn adult_shown_when_setting_on() {
    let e = env();
    show_adult(&e);
    let cards = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Lora), "")
        .await
        .unwrap()
        .cards;
    let c = cards
        .iter()
        .find(|c| c.repo.as_deref() == Some("Dremmar/nsfw-xl"))
        .unwrap();
    assert!(c.adult);
    // A licence missing from the card reads "check licence".
    assert_eq!(c.label.use_, Use::Check);
}

#[test]
fn adult_by_name_keyword() {
    // Recorded: a repository with NSFW in its name and no adult tag.
    let v = fixture_json("repo-nsfw-name.json");
    assert!(
        !v["tags"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t == "not-for-all-audiences")
    );
    assert!(is_adult(&model_of(v["id"].as_str().unwrap(), &[])));
    for name in [
        "a/XXX-style",
        "a/porn-lora",
        "a/hentai",
        "a/Nude-lora",
        "a/naked",
        "a/Lewd",
        "a/erotic-xl",
    ] {
        assert!(is_adult(&model_of(name, &[])), "{name}");
    }
    assert!(is_adult(&model_of("a/plain", &["not-for-all-audiences"])));
    assert!(!is_adult(&model_of(
        "ostris/watercolor_style_lora_sdxl",
        &["lora"]
    )));
}

#[tokio::test]
async fn adult_by_name_is_hidden_in_search() {
    let e = env();
    let mut page: Vec<Value> =
        serde_json::from_slice(&e.hub.lora_page.lock().unwrap().clone()).unwrap();
    let mut k = fixture_json("repo-nsfw-name.json");
    k.as_object_mut().unwrap().remove("siblings");
    page.push(k);
    *e.hub.lora_page.lock().unwrap() = serde_json::to_vec(&page).unwrap();
    let cards = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Lora), "")
        .await
        .unwrap()
        .cards;
    assert!(!ids(&cards).contains(&"Kakelaka/Smnth_v1_NSFW1"));
}

#[tokio::test]
async fn many_files_need_a_pick() {
    let e = env();
    let r = hf_repo(&e.hub, "ByteDance/SDXL-Lightning").await;
    let Ok(Choice::Pick(list)) = choose_files(AddonKind::Lora, &r, None) else {
        panic!("a pick is needed")
    };
    assert!(list.contains(&"sdxl_lightning_4step_lora.safetensors".to_string()));
    // The 7 GB full checkpoints are not LoRAs of 2 GB or less.
    assert!(
        !list.contains(&"sdxl_lightning_4step.safetensors".to_string()),
        "{list:?}"
    );
    // A named file is taken as is.
    let one = choose_files(
        AddonKind::Lora,
        &r,
        Some("sdxl_lightning_8step_lora.safetensors"),
    );
    assert!(
        matches!(one, Ok(Choice::Files(f)) if f == vec!["sdxl_lightning_8step_lora.safetensors".to_string()])
    );
    assert_eq!(
        choose_files(AddonKind::Lora, &r, Some("README.md")).err(),
        Some("noSafetensors")
    );
}

#[tokio::test]
async fn a_single_top_level_safetensors_is_chosen() {
    let e = env();
    let r = hf_repo(&e.hub, "Dremmar/nsfw-xl").await;
    let got = choose_files(AddonKind::Lora, &r, None);
    assert!(
        matches!(got, Ok(Choice::Files(f)) if f == vec!["nsfw-xl-2.0.safetensors".to_string()])
    );
}

#[tokio::test]
async fn only_bin_refused() {
    let e = env();
    let r = hf_repo(&e.hub, "lora-library/B-LoRA-teddybear").await;
    assert_eq!(
        choose_files(AddonKind::Lora, &r, None).err(),
        Some("onlyPickle")
    );
    assert_eq!(
        choose_files(AddonKind::Lora, &r, Some("pytorch_lora_weights.bin")).err(),
        Some("onlyPickle")
    );
    let mut none = r.clone();
    none.files.retain(|(f, _)| f == "README.md");
    assert_eq!(
        choose_files(AddonKind::Lora, &none, None).err(),
        Some("noSafetensors")
    );
}

#[tokio::test]
async fn controlnet_prefers_fp16_file() {
    let e = env();
    let canny = hf_repo(&e.hub, "diffusers/controlnet-canny-sdxl-1.0").await;
    let got = choose_files(AddonKind::Controlnet, &canny, None);
    assert!(
        matches!(&got, Ok(Choice::Files(f))
        if *f == vec!["config.json".to_string(), "diffusion_pytorch_model.fp16.safetensors".to_string()]),
        "{got:?}"
    );
    let union = hf_repo(&e.hub, "xinsir/controlnet-union-sdxl-1.0").await;
    let got = choose_files(AddonKind::Controlnet, &union, None);
    assert!(
        matches!(&got, Ok(Choice::Files(f))
        if *f == vec!["config.json".to_string(), "diffusion_pytorch_model.safetensors".to_string()]),
        "{got:?}"
    );
    let mut bare = union.clone();
    bare.files.retain(|(f, _)| f != "config.json");
    assert_eq!(
        choose_files(AddonKind::Controlnet, &bare, None).err(),
        Some("notDiffusersControlnet")
    );
}

#[tokio::test]
async fn caps_by_kind() {
    let e = env();
    let mut r = hf_repo(&e.hub, "Dremmar/nsfw-xl").await;
    for f in r
        .files
        .iter_mut()
        .filter(|(n, _)| n.ends_with(".safetensors"))
    {
        f.1 = 2_500_000_000;
    }
    assert_eq!(
        choose_files(AddonKind::Lora, &r, None).err(),
        Some("tooBig")
    );
    assert_eq!(
        choose_files(AddonKind::Lora, &r, Some("nsfw-xl-2.0.safetensors")).err(),
        Some("tooBig")
    );
    // The same size is fine for a ControlNet (8 GB) and an IP-Adapter (6 GB).
    let mut c = hf_repo(&e.hub, "xinsir/controlnet-union-sdxl-1.0").await;
    for f in c
        .files
        .iter_mut()
        .filter(|(n, _)| n == "diffusion_pytorch_model.safetensors")
    {
        f.1 = 8_500_000_000;
    }
    assert_eq!(
        choose_files(AddonKind::Controlnet, &c, None).err(),
        Some("tooBig")
    );
    let ip = choose_files(AddonKind::Ipadapter, &r, Some("nsfw-xl-2.0.safetensors"));
    assert!(matches!(ip, Ok(Choice::Files(_))), "{ip:?}");
}

#[tokio::test]
async fn cards_show_the_size_and_why_a_repository_is_refused() {
    let e = env();
    let cards = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Controlnet), "")
        .await
        .unwrap()
        .cards;
    // A repository that is a plain diffusers ControlNet has a size; one without a config.json says why.
    let ok = cards
        .iter()
        .find(|c| c.repo.as_deref() == Some("diffusers/controlnet-depth-sdxl-1.0"))
        .unwrap();
    assert_eq!(ok.why, None, "{ok:?}");
    assert_eq!(
        ok.files,
        ["config.json", "diffusion_pytorch_model.fp16.safetensors"]
    );
    assert_eq!(ok.bytes, 2_500_001_000);
    let bad = cards
        .iter()
        .find(|c| c.repo.as_deref() == Some("thibaud/controlnet-openpose-sdxl-1.0"))
        .unwrap();
    assert_eq!(bad.why.as_deref(), Some("notDiffusersControlnet"));
    assert!(bad.files.is_empty() && bad.bytes == 0);
    assert_eq!(bad.label.use_, Use::Check);
}

#[tokio::test]
async fn installed_flag() {
    let e = env();
    let id = "hf--ostris--watercolor_style_lora_sdxl";
    let dir = e.m.paths.addons().join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("addon.json"),
        json!({"id": id, "name": "Watercolor", "kind": "lora", "base": [BASE], "source": "huggingface",
               "repo": "ostris/watercolor_style_lora_sdxl", "files": [], "licence": "apache-2.0", "installedAt": 1})
        .to_string(),
    )
    .unwrap();
    let cards = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Lora), "")
        .await
        .unwrap()
        .cards;
    let c = cards
        .iter()
        .find(|c| c.repo.as_deref() == Some("ostris/watercolor_style_lora_sdxl"))
        .unwrap();
    assert!(c.installed);
    assert!(
        cards
            .iter()
            .filter(|c| c.repo.as_deref() != Some("ostris/watercolor_style_lora_sdxl"))
            .all(|c| !c.installed)
    );
}

#[tokio::test]
async fn unknown_family_is_not_found() {
    let e = env();
    let err = addon_cards(&e.m, "nope", None, "").await.unwrap_err();
    assert_eq!(err.status.as_u16(), 404);
}

#[tokio::test]
async fn preview_picks_first_small_image() {
    let e = env();
    let (bytes, ct) = addon_store::preview(&e.m, "xinsir/controlnet-union-sdxl-1.0")
        .await
        .unwrap();
    assert_eq!((bytes.as_slice(), ct), (b"IMAGE".as_slice(), "image/webp"));
    let resolve: Vec<String> = e
        .hub
        .asked()
        .into_iter()
        .filter(|u| u.contains("/resolve/"))
        .collect();
    assert_eq!(resolve.len(), 1);
    assert!(
        resolve[0].contains("images/000000_pose_concat.webp"),
        "{}",
        resolve[0]
    );
    // Kept for ten minutes: no second fetch.
    addon_store::preview(&e.m, "xinsir/controlnet-union-sdxl-1.0")
        .await
        .unwrap();
    assert_eq!(
        e.hub
            .asked()
            .iter()
            .filter(|u| u.contains("/resolve/"))
            .count(),
        1
    );
}

#[tokio::test]
async fn preview_skips_big_images_and_refuses_none() {
    let e = env();
    // The canny repository's first pictures are over 2 MB: the first of 2 MB or less is taken.
    addon_store::preview(&e.m, "diffusers/controlnet-canny-sdxl-1.0")
        .await
        .unwrap();
    let url = e
        .hub
        .asked()
        .into_iter()
        .find(|u| u.contains("/resolve/"))
        .unwrap();
    assert!(url.ends_with("out_hug_lab_7.png"), "{url}");
    // No picture at all: not found.
    let err = addon_store::preview(&e.m, "lora-library/B-LoRA-teddybear")
        .await
        .unwrap_err();
    assert_eq!(err.status.as_u16(), 404);
}

#[tokio::test]
async fn preview_refused_for_adult() {
    let e = env();
    for repo in ["Dremmar/nsfw-xl", "Kakelaka/Smnth_v1_NSFW1"] {
        let err = addon_store::preview(&e.m, repo).await.unwrap_err();
        assert_eq!(err.status.as_u16(), 403, "{repo}");
    }
    assert!(e.hub.asked().iter().all(|u| !u.contains("/resolve/")));
    show_adult(&e);
    // An extension in capitals still counts as a picture.
    let (_, ct) = addon_store::preview(&e.m, "Kakelaka/Smnth_v1_NSFW1")
        .await
        .unwrap();
    assert_eq!(ct, "image/jpeg");
}

#[tokio::test(flavor = "multi_thread")]
async fn setting_only_human_changes_it() {
    let mut core = Core::boot().await;
    let r = core
        .api(
            "PUT",
            "/api/settings",
            Some(json!({"showAdultAddons": true, "actor": agent()})),
        )
        .await;
    assert_eq!(r.status, 403, "{}", r.text());
    let g = core.get("/api/settings").await;
    assert_eq!(g.json()["showAdultAddons"], false);
    let r = core
        .api(
            "PUT",
            "/api/settings",
            Some(json!({"showAdultAddons": true})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        core.get("/api/settings").await.json()["showAdultAddons"],
        true
    );
    let r = core
        .api(
            "PUT",
            "/api/settings",
            Some(json!({"showAdultAddons": false, "actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        core.get("/api/settings").await.json()["showAdultAddons"],
        false
    );
    core.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn addons_route_lists_installed_and_verified() {
    let mut core = Core::boot().await;
    let id = "hf--org--mine";
    let dir = core.home.path().join("addons").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("addon.json"),
        json!({"id": id, "name": "Mine", "kind": "lora", "base": [BASE], "source": "huggingface", "repo": "org/mine",
               "files": [{"path": "files/a.safetensors", "sha256": "d".repeat(64), "bytes": 5}],
               "licence": "cc-by-nc-4.0", "installedAt": 1})
        .to_string(),
    )
    .unwrap();
    let r = core.get("/api/addons").await;
    assert_eq!(r.status, 200, "{}", r.text());
    let list = r.json();
    let mine = list
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == id)
        .expect("installed one is listed");
    assert_eq!(mine["installed"], true);
    assert_eq!(mine["label"]["use"], "nonCommercial");
    core.close().await;
}

#[tokio::test]
async fn preview_body_is_bounded() {
    let e = env();
    *e.hub.image.lock().unwrap() = vec![0u8; 2_000_001];
    let err = addon_store::preview(&e.m, "xinsir/controlnet-union-sdxl-1.0")
        .await
        .unwrap_err();
    assert_eq!(err.status.as_u16(), 502);
    // Nothing was kept: a good body now is fetched and served.
    *e.hub.image.lock().unwrap() = b"IMAGE".to_vec();
    assert!(
        addon_store::preview(&e.m, "xinsir/controlnet-union-sdxl-1.0")
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_verified_repository_never_shows_as_a_search_card() {
    let e = env_with(&[verified_pixel_art()]);
    // The verified entry does not match this search, its repository is in the results all the same.
    let cards = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Lora), "watercolor")
        .await
        .unwrap()
        .cards;
    assert!(
        !ids(&cards).contains(&"nerijs/pixel-art-xl"),
        "{:?}",
        ids(&cards)
    );
}

#[tokio::test]
async fn adult_words_in_the_organisation_do_not_count() {
    assert!(!is_adult(&model_of("nudelab/plain-style", &[])));
    assert!(is_adult(&model_of("nudelab/nsfw-style", &[])));
}

/// M6: when Hugging Face cannot be read (every repository read fails, or the search itself), the verified cards still
/// come, with `hfFailed` saying the Hugging Face part did not.
#[tokio::test]
async fn hugging_face_failing_keeps_the_verified_cards() {
    for search in [false, true] {
        let e = env_with(&[verified_pixel_art()]);
        if search {
            *e.hub.search_fail.lock().unwrap() = true;
        } else {
            *e.hub.repos_fail.lock().unwrap() = true;
        }
        let got = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Lora), "")
            .await
            .unwrap();
        assert!(got.hf_failed, "search failing: {search}");
        assert_eq!(
            ids(&got.cards),
            ["nerijs/pixel-art-xl"],
            "search failing: {search}"
        );
        assert!(got.cards[0].verified);
        let v = serde_json::to_value(&got).unwrap();
        assert_eq!(v["hfFailed"], true);
        assert!(v["cards"].is_array());
    }
    // When it answers, nothing failed.
    let e = env_with(&[verified_pixel_art()]);
    let got = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Lora), "")
        .await
        .unwrap();
    assert!(!got.hf_failed);
    assert!(got.cards.len() > 1);
}

/// M5: a verified card shows its entry's trigger words, and says gated when the entry does.
#[tokio::test]
async fn verified_cards_have_trigger_words_and_gated() {
    let mut gated = verified_pixel_art();
    gated["id"] = json!("hf--org--gated-style");
    gated["repo"] = json!("org/gated-style");
    gated["name"] = json!("Gated style");
    gated["gated"] = json!(true);
    gated["trigger"] = json!([]);
    let e = env_with(&[verified_pixel_art(), gated]);
    let cards = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Lora), "")
        .await
        .unwrap()
        .cards;
    let pixel = cards
        .iter()
        .find(|c| c.id == "hf--nerijs--pixel-art-xl")
        .unwrap();
    assert_eq!(pixel.trigger, ["pixel art"]);
    assert!(!pixel.gated);
    let g = cards
        .iter()
        .find(|c| c.id == "hf--org--gated-style")
        .unwrap();
    assert!(g.gated);
    assert!(g.trigger.is_empty());
}

/// M7: a card is installed when its own add-on is, not when another file of the same repository is.
#[tokio::test]
async fn installed_flag_is_by_addon_id() {
    let e = env_with(&[verified_pixel_art()]);
    // Another file of each repository, installed from Hugging Face.
    for (id, repo) in [
        ("hf--nerijs--pixel-art-xl--other", "nerijs/pixel-art-xl"),
        (
            "hf--ostris--watercolor_style_lora_sdxl--other",
            "ostris/watercolor_style_lora_sdxl",
        ),
    ] {
        let dir = e.m.paths.addons().join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("addon.json"),
            json!({"id": id, "name": "Other", "kind": "lora", "base": [BASE], "source": "huggingface",
                   "repo": repo, "files": [], "licence": "apache-2.0", "installedAt": 1})
            .to_string(),
        )
        .unwrap();
    }
    let cards = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Lora), "")
        .await
        .unwrap()
        .cards;
    assert!(cards.iter().all(|c| !c.installed), "{cards:?}");
}

/// L3: with adult add-ons off, a collection that is not flagged adult lists none of its files with adult names, and
/// one whose every file has one is adult (hidden); with them on, both show as they are.
#[tokio::test]
async fn adult_file_names_are_hidden_with_the_setting_off() {
    let e = env();
    let mut page: Vec<Value> =
        serde_json::from_slice(&e.hub.lora_page.lock().unwrap().clone()).unwrap();
    for id in ["acme/collection", "acme/all-spicy"] {
        page.push(json!({"id": id, "downloads": 5, "tags": ["lora"], "cardData": {"license": "apache-2.0"}}));
    }
    *e.hub.lora_page.lock().unwrap() = serde_json::to_vec(&page).unwrap();
    let cards = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Lora), "")
        .await
        .unwrap()
        .cards;
    let c = cards
        .iter()
        .find(|c| c.repo.as_deref() == Some("acme/collection"))
        .expect("the collection shows");
    assert_eq!(c.choices, ["calm-a.safetensors", "calm-b.safetensors"]);
    assert!(!c.adult);
    assert!(
        !ids(&cards).contains(&"acme/all-spicy"),
        "{:?}",
        ids(&cards)
    );

    show_adult(&e);
    let cards = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Lora), "")
        .await
        .unwrap()
        .cards;
    let c = cards
        .iter()
        .find(|c| c.repo.as_deref() == Some("acme/collection"))
        .unwrap();
    assert_eq!(c.choices.len(), 3, "{c:?}");
    let s = cards
        .iter()
        .find(|c| c.repo.as_deref() == Some("acme/all-spicy"))
        .expect("shown when on");
    assert!(s.adult);
}

#[tokio::test]
async fn list_hides_adult_add_ons_unless_shown() {
    let mut adult = verified_pixel_art();
    adult["id"] = json!("hf--org--spicy-verified");
    adult["name"] = json!("Spicy verified");
    adult["repo"] = json!("org/spicy-verified");
    adult["adult"] = json!(true);
    let e = env_with(&[adult]);
    let id = "hf--org--spicy";
    let dir = e.m.paths.addons().join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("addon.json"),
        json!({"id": id, "name": "Spicy", "kind": "lora", "base": [BASE], "source": "huggingface", "repo": "org/spicy",
               "page": "https://huggingface.co/org/spicy", "trigger": ["spicy"], "preview": "preview.png", "adult": true,
               "files": [{"path": "files/a.safetensors", "sha256": "d".repeat(64), "bytes": 5}],
               "licence": "mit", "installedAt": 1})
        .to_string(),
    )
    .unwrap();
    let list = addon_store::list(&e.m);
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(
        list[0],
        json!({"id": id, "kind": "lora", "adult": true, "hidden": true, "bytes": 5, "installed": true})
    );
    show_adult(&e);
    let list = addon_store::list(&e.m);
    assert_eq!(list.len(), 2);
    assert!(
        list.iter()
            .any(|a| a["id"] == id && a["name"] == "Spicy" && a.get("hidden").is_none())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn addon_routes_refuse_bad_requests() {
    let mut core = Core::boot().await;
    for (path, status) in [
        ("/api/addons/hf?kind=lora", 400),
        ("/api/addons/hf?family=x&kind=banana", 400),
        ("/api/addons/hf/preview?repo=a/../b", 400),
        ("/api/addons/hf/preview?repo=a", 400),
        ("/api/addons/hf/preview", 400),
    ] {
        let r = core.get(path).await;
        assert_eq!(r.status, status, "{path}: {}", r.text());
    }
    core.close().await;
}

/// The preview's repository is checked as strictly as an install's (`org/name`, plain parts) before anything is read.
#[tokio::test]
async fn preview_repo_is_a_plain_org_name() {
    let e = env();
    for bad in [
        "a/../b", "a/b/c", "a", "./b", "a/.", "a/b c", "a/b?x=1", "a/%2e%2e", "/b", "a/",
    ] {
        let err = addon_store::preview(&e.m, bad).await.unwrap_err();
        assert_eq!(err.status.as_u16(), 400, "{bad}");
    }
    assert!(e.hub.asked().is_empty(), "{:?}", e.hub.asked());
    addon_store::preview(&e.m, "xinsir/controlnet-union-sdxl-1.0")
        .await
        .unwrap();
}

/// A failed search (a rate limit) is remembered for a short while: opening the store again does not ask Hugging Face
/// again at once, and still says `hfFailed`.
#[tokio::test]
async fn a_failed_search_is_not_asked_again_at_once() {
    let e = env_with(&[verified_pixel_art()]);
    *e.hub.search_fail.lock().unwrap() = true;
    for _ in 0..3 {
        let got = addon_cards(&e.m, "sdxl-test", Some(AddonKind::Lora), "")
            .await
            .unwrap();
        assert!(got.hf_failed);
        assert_eq!(ids(&got.cards), ["nerijs/pixel-art-xl"]);
    }
    assert_eq!(e.hub.searches().len(), 1, "{:?}", e.hub.searches());
    // Another search is its own key.
    addon_cards(&e.m, "sdxl-test", Some(AddonKind::Lora), "pixel")
        .await
        .unwrap();
    assert_eq!(e.hub.searches().len(), 2, "{:?}", e.hub.searches());
}

/// I1: a family made for many base models costs a bounded number of Hugging Face reads when the store opens: the
/// results of every base together stop at the per-search limit (20, each repository once), and at most four bases
/// are searched.
#[tokio::test]
async fn many_bases_cost_a_bounded_number_of_reads() {
    let reads = |e: &Env| {
        e.hub
            .asked()
            .iter()
            .filter(|u| u.contains("/api/models/"))
            .count()
    };
    for (per_search, searches, cards) in [(10, 2, 20), (2, 4, 8)] {
        let e = env();
        let path = e.tmp.path().join("families/sdxl-test/family.json");
        let mut fam: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        fam["id"] = json!("many");
        fam["addons"] = json!({
            "base": (0..10).map(|i| format!("org/base-{i}")).collect::<Vec<_>>(),
            "lora": true, "controlnet": false, "ipadapter": false
        });
        let dir = e.tmp.path().join("families/many");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("family.json"), fam.to_string()).unwrap();
        *e.hub.distinct.lock().unwrap() = per_search;
        let got = addon_cards(&e.m, "many", Some(AddonKind::Lora), "")
            .await
            .unwrap();
        assert_eq!(e.hub.searches().len(), searches, "{:?}", e.hub.searches());
        assert_eq!(reads(&e), cards, "{per_search} a search");
        assert_eq!(got.cards.len(), cards);
        assert!(!got.hf_failed);
    }
}
