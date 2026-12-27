//! Add-ons (stage 2c, Decisions 2, 3 and 5): the records on disk, the verified and blocked lists, and which families
//! take which kinds.
use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{Tmp, repo_root};
use ed25519_dalek::Signer;
use ovs_core::models::Models;
use ovs_core::models::addons::{Addon, AddonKind, AddonSupport, fits, hf_addon_id};
use ovs_core::models::family::Family;
use serde_json::{Value, json};

struct Site(std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>);
impl ovs_core::agent_install::Fetch for Site {
    fn get(&self, url: &str) -> std::io::Result<Vec<u8>> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .find(|(k, _)| url.ends_with(k.as_str()))
            .map(|(_, v)| v.clone())
            .ok_or_else(|| std::io::Error::other("404"))
    }
}

fn models_with(tmp: &Tmp, fetch: Arc<Site>) -> Models {
    crate::common::models(
        tmp.path().join("recipes"),
        PathBuf::from("engine"),
        tmp.path().join("홈 home"),
        ovs_core::process::real_spawner(),
        fetch,
        None,
    )
    .with_families_dir(tmp.path().join("families"))
    .with_addons_dir(tmp.path().join("bundled addons"))
}

fn models(tmp: &Tmp) -> Models {
    models_with(tmp, Arc::new(Site(Default::default())))
}

fn record(id: &str, kind: &str, base: &str, sha: &str) -> Value {
    json!({
        "id": id, "name": format!("Name of {id}"), "kind": kind, "base": [base], "source": "huggingface",
        "repo": "org/name", "revision": "f332072aa78be7aecdf3ee76d5c247082da564a6",
        "files": [{"path": "files/a.safetensors", "sha256": sha, "bytes": 1000}],
        "weight": "files/a.safetensors", "licence": "apache-2.0", "adult": false, "trigger": ["pixel"],
        "installedAt": 1
    })
}

fn put_installed(m: &Models, id: &str, v: &Value) {
    let dir = m.paths.addons().join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("addon.json"), v.to_string()).unwrap();
}

fn put_json(dir: &Path, name: &str, v: &Value) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(name), v.to_string()).unwrap();
}

fn sha(c: char) -> String {
    c.to_string().repeat(64)
}

fn sample(kind: AddonKind, base: &str) -> Addon {
    serde_json::from_value(json!({
        "id": "x", "name": "X", "kind": match kind {
            AddonKind::Lora => "lora", AddonKind::Controlnet => "controlnet", AddonKind::Ipadapter => "ipadapter" },
        "base": [base], "source": "verified", "files": [], "licence": "mit"
    }))
    .unwrap()
}

#[test]
fn reads_installed_records() {
    let tmp = Tmp::new("ovs-addons-");
    let m = models(&tmp);
    assert!(m.installed_addons().is_empty());
    put_installed(
        &m,
        "hf--org--b",
        &record("hf--org--b", "lora", "a/b", &sha('b')),
    );
    put_installed(
        &m,
        "hf--org--a",
        &record("hf--org--a", "controlnet", "a/b", &sha('a')),
    );
    let got = m.installed_addons();
    assert_eq!(
        got.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        ["hf--org--a", "hf--org--b"]
    );
    assert_eq!(got[0].kind, AddonKind::Controlnet);
    assert_eq!(got[1].trigger, ["pixel"]);
    assert_eq!(got[1].files[0].bytes, 1000);
    assert_eq!(got[1].installed_at, Some(1));
    assert_eq!(m.addon("hf--org--b").unwrap().name, "Name of hf--org--b");
    assert!(m.addon("hf--nope").is_none());
    // The wire form is camelCase.
    let v = serde_json::to_value(&got[1]).unwrap();
    assert_eq!(v["licence"], "apache-2.0");
    assert!(v.get("installedAt").is_some());
}

#[test]
fn skips_a_broken_record() {
    let tmp = Tmp::new("ovs-addons-");
    let m = models(&tmp);
    put_installed(&m, "good", &record("good", "lora", "a/b", &sha('a')));
    let bad = m.paths.addons().join("bad");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("addon.json"), "{ not json").unwrap();
    // A folder that is being filled, a folder without a record, and a record that names another folder.
    put_installed(
        &m,
        ".partial",
        &record(".partial", "lora", "a/b", &sha('a')),
    );
    std::fs::create_dir_all(m.paths.addons().join("empty")).unwrap();
    put_installed(
        &m,
        "liar",
        &record("someone-else", "lora", "a/b", &sha('a')),
    );
    let ids: Vec<String> = m.installed_addons().into_iter().map(|a| a.id).collect();
    assert_eq!(ids, ["good"]);
}

#[test]
fn verified_online_beats_bundled() {
    let tmp = Tmp::new("ovs-addons-");
    let m = models(&tmp);
    let bundled = tmp.path().join("bundled addons");
    let mut a = record("lcm", "lora", "a/b", &sha('a'));
    a["source"] = json!("verified");
    a["name"] = json!("Bundled LCM");
    put_json(&bundled, "lcm.json", &a);
    let mut only = record("only-bundled", "lora", "a/b", &sha('b'));
    only["source"] = json!("verified");
    put_json(&bundled, "only-bundled.json", &only);
    put_json(
        &bundled,
        "blocked.json",
        &json!([{"sha256": sha('f'), "why": "x"}]),
    );
    a["name"] = json!("Online LCM");
    put_json(&m.paths.registry_addons(), "lcm.json", &a);
    put_json(
        &m.paths.registry_addons(),
        "broken.json",
        &json!({"nope": 1}),
    );
    let v = m.verified_addons();
    let names: Vec<(&str, &str)> = v.iter().map(|a| (a.id.as_str(), a.name.as_str())).collect();
    assert_eq!(
        names,
        [
            ("lcm", "Online LCM"),
            ("only-bundled", "Name of only-bundled")
        ]
    );
}

#[test]
fn blocked_by_any_file_hash() {
    let tmp = Tmp::new("ovs-addons-");
    let m = models(&tmp);
    assert!(m.blocked().is_empty());
    put_json(
        &m.paths.registry_addons(),
        "blocked.json",
        &json!([{"sha256": sha('c').to_uppercase(), "why": "malicious pickle"}]),
    );
    assert_eq!(m.blocked(), [(sha('c'), "malicious pickle".to_string())]);
    let mut v = record("a", "lora", "a/b", &sha('a'));
    v["files"] = json!([
        {"path": "files/a.safetensors", "sha256": sha('a'), "bytes": 1},
        {"path": "files/b.safetensors", "sha256": sha('c'), "bytes": 1}
    ]);
    let hit: Addon = serde_json::from_value(v).unwrap();
    assert_eq!(
        m.addon_is_blocked(&hit).as_deref(),
        Some("malicious pickle")
    );
    let clean: Addon = serde_json::from_value(record("b", "lora", "a/b", &sha('a'))).unwrap();
    assert_eq!(m.addon_is_blocked(&clean), None);
}

#[test]
fn support_from_family_json() {
    let tmp = Tmp::new("ovs-addons-");
    let m = models(&tmp).with_families_dir(repo_root().join("crates/ovs-core/tests/fixtures"));
    let f = m.family("z-image-turbo").unwrap();
    assert_eq!(
        m.addon_support(&f),
        AddonSupport {
            base: vec!["Tongyi-MAI/Z-Image-Turbo".into()],
            lora: true,
            controlnet: false,
            ipadapter: false
        }
    );
}

/// A generated family (2b) with no `addons`: the pipeline class decides, the base is its recipe's repo.
fn generated_family(m: &Models, id: &str, class: Option<&str>, repo: &str) -> Family {
    let dir = m.paths.home_families().join(id);
    let part = json!({"role": "denoiser", "variants": [{"id": "bf16", "precision": "bf16", "format": "safetensors",
        "files": {"repo": "mirror/other", "allow": ["unet/*"], "revision": "f332072aa78be7aecdf3ee76d5c247082da564a6"},
        "vramGb": 1, "diskGb": 1}]});
    let mut fam = json!({"id": id, "name": id, "parts": {"unet": part}, "generated": true});
    if let Some(c) = class {
        fam["pipeline"] = json!(format!("diffusers:{c}"));
    }
    put_json(&dir, "family.json", &fam);
    let rdir = m.paths.generated_recipes().join(id);
    put_json(
        &rdir,
        "recipe.json",
        &json!({"id": id, "name": id, "kind": "image", "license": "mit", "commercial": true, "reviewed": false,
            "vramGb": 1, "diskGb": 1, "python": {"torch": true}, "inputs": [], "output": "image",
            "family": id, "repo": repo}),
    );
    m.family(id).unwrap()
}

#[test]
fn support_derived_for_a_2b_family() {
    let tmp = Tmp::new("ovs-addons-");
    let m = models(&tmp);
    let kinds = |class: Option<&str>, repo: &str| {
        let f = generated_family(&m, &format!("g-{}", class.unwrap_or("none")), class, repo);
        assert!(f.addons.is_none());
        let s = m.addon_support(&f);
        (s.base.clone(), s.lora, s.controlnet, s.ipadapter)
    };
    let b = |r: &str| vec![r.to_string()];
    assert_eq!(
        kinds(Some("StableDiffusionXLPipeline"), "s/xl"),
        (b("s/xl"), true, true, true)
    );
    assert_eq!(
        kinds(Some("StableDiffusionPipeline"), "s/15"),
        (b("s/15"), true, true, true)
    );
    assert_eq!(
        kinds(Some("FluxPipeline"), "b/flux"),
        (b("b/flux"), true, true, false)
    );
    assert_eq!(
        kinds(Some("QwenImagePipeline"), "q/img"),
        (b("q/img"), true, true, false)
    );
    assert_eq!(
        kinds(Some("ZImagePipeline"), "t/z"),
        (b("t/z"), true, false, false)
    );
    assert_eq!(
        kinds(Some("WanPipeline"), "w/wan"),
        (b("w/wan"), true, false, false)
    );
    assert_eq!(
        kinds(Some("SanaPipeline"), "n/sana"),
        (b("n/sana"), false, false, false)
    );
    assert_eq!(kinds(None, "x/y"), (b("x/y"), false, false, false));
    // The one table the generator writes a new family's `addons` from.
    let s = ovs_core::models::generated::addon_support_for("StableDiffusionXLPipeline", "s/xl");
    assert!(s.lora && s.controlnet && s.ipadapter && s.base == ["s/xl"]);
}

/// A generated family wrote its `addons` when it was made: what its pipeline takes is read from the table now (a later
/// change to the table reaches it), while the stored base (its repository and the card's base models) is kept.
#[test]
fn a_generated_familys_kinds_come_from_the_table() {
    let tmp = Tmp::new("ovs-addons-");
    let m = models(&tmp);
    let id = "g-stale";
    generated_family(&m, id, Some("StableDiffusionXLPipeline"), "s/xl");
    let path = m.paths.home_families().join(id).join("family.json");
    let mut fam: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    fam["addons"] = json!({"base": ["s/xl", "stabilityai/stable-diffusion-xl-base-1.0"],
        "lora": false, "controlnet": false, "ipadapter": true});
    put_json(path.parent().unwrap(), "family.json", &fam);
    let f = m.family(id).unwrap();
    assert!(f.generated);
    assert_eq!(
        m.addon_support(&f),
        AddonSupport {
            base: vec![
                "s/xl".into(),
                "stabilityai/stable-diffusion-xl-base-1.0".into()
            ],
            lora: true,
            controlnet: true,
            ipadapter: true
        }
    );
    // A family written by hand keeps its own `addons`.
    let mut hand = fam.clone();
    hand["id"] = json!("by-hand");
    hand.as_object_mut().unwrap().remove("generated");
    put_json(
        &tmp.path().join("families").join("by-hand"),
        "family.json",
        &hand,
    );
    let f = m.family("by-hand").unwrap();
    assert!(!f.generated);
    let s = m.addon_support(&f);
    assert!(!s.lora && !s.controlnet && s.ipadapter, "{s:?}");
}

#[test]
fn fits_by_base_case_insensitive() {
    let s = AddonSupport {
        base: vec!["Tongyi-MAI/Z-Image-Turbo".into()],
        lora: true,
        controlnet: true,
        ipadapter: false,
    };
    assert_eq!(
        fits(&sample(AddonKind::Lora, "tongyi-mai/z-image-turbo"), &s),
        Ok(())
    );
    assert_eq!(
        fits(&sample(AddonKind::Lora, "stabilityai/sdxl"), &s),
        Err("otherBase")
    );
    let none = AddonSupport {
        base: vec![],
        lora: true,
        controlnet: true,
        ipadapter: true,
    };
    assert_eq!(
        fits(&sample(AddonKind::Lora, "a/b"), &none),
        Err("otherBase")
    );
}

#[test]
fn kind_not_taken() {
    let s = AddonSupport {
        base: vec!["a/b".into()],
        lora: true,
        controlnet: false,
        ipadapter: false,
    };
    assert_eq!(fits(&sample(AddonKind::Lora, "a/b"), &s), Ok(()));
    assert_eq!(
        fits(&sample(AddonKind::Controlnet, "a/b"), &s),
        Err("kindNotTaken")
    );
    assert_eq!(
        fits(&sample(AddonKind::Ipadapter, "A/B"), &s),
        Err("kindNotTaken")
    );
}

#[test]
fn ids() {
    assert_eq!(hf_addon_id("Org/Name", None), "hf--org--name");
    assert_eq!(
        hf_addon_id("Org/Name", Some("Pixel-Art.safetensors")),
        "hf--org--name--pixel-art"
    );
    assert_eq!(
        hf_addon_id(
            "h94/IP-Adapter",
            Some("sdxl_models/ip-adapter_sdxl.safetensors")
        ),
        "hf--h94--ip-adapter--ip-adapter_sdxl"
    );
}

// --- the signed online list with add-ons and blocked hashes -------------------------------------------------------

fn key() -> ed25519_dalek::SigningKey {
    ed25519_dalek::SigningKey::from_bytes(&[7u8; 32])
}

fn digest(b: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// Serves a signed list of one recipe, `ids` as add-ons and `blocked`; `tamper` changes the first add-on file after
/// it was listed. `with_addons` false: a list from before add-ons (no such fields).
fn publish(site: &Site, ids: &[&str], blocked: &[&str], tamper: bool, with_addons: bool) {
    let mut files = site.0.lock().unwrap();
    files.clear();
    let recipe = json!({"id": "reg-a", "name": "a", "kind": "image", "license": "MIT", "commercial": true,
        "reviewed": true, "vramGb": 4, "diskGb": 1, "python": {"torch": true}, "inputs": [], "output": "image"})
    .to_string()
    .into_bytes();
    files.insert("/reg-a/recipe.json".into(), recipe.clone());
    let card: Value = serde_json::from_slice(&recipe).unwrap();
    let mut index = json!({"version": 3, "generated": "2026-12-10T00:00:00.000Z",
        "recipes": [{"id": "reg-a", "card": card, "files": [{"path": "recipe.json", "sha256": digest(&recipe)}]}]});
    if with_addons {
        let mut entries = vec![];
        for (n, id) in ids.iter().enumerate() {
            let mut a = record(id, "lora", "a/b", &sha('a'));
            a["source"] = json!("verified");
            a.as_object_mut().unwrap().remove("installedAt");
            let body = a.to_string().into_bytes();
            entries.push(json!({"id": id, "files": [{"path": format!("{id}.json"), "sha256": digest(&body)}]}));
            let served = if tamper && n == 0 {
                b"{\"id\":\"evil\"}".to_vec()
            } else {
                body
            };
            files.insert(format!("/addons/{id}.json"), served);
        }
        index["addons"] = json!(entries);
        index["blocked"] = json!(
            blocked
                .iter()
                .map(
                    |c| json!({"sha256": sha(c.chars().next().unwrap()), "why": format!("bad {c}")})
                )
                .collect::<Vec<_>>()
        );
    }
    let bytes = serde_json::to_vec(&index).unwrap();
    let sig: String = key()
        .sign(&bytes)
        .to_bytes()
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect();
    files.insert("/index.json".into(), bytes);
    files.insert("/index.json.sig".into(), sig.into_bytes());
}

#[tokio::test(flavor = "multi_thread")]
async fn registry_index_with_addons_and_blocked_verifies() {
    let tmp = Tmp::new("ovs-addons-");
    let site = Arc::new(Site(Default::default()));
    let m = models_with(&tmp, site.clone());
    let k = key().verifying_key().to_bytes();
    m.use_registry_key(k);

    publish(&site, &["lcm", "pixel"], &["e"], false, true);
    ovs_core::models::registry::refresh_with_key(&m, "https://reg.test", &k)
        .await
        .unwrap();
    let ids: Vec<String> = m.verified_addons().into_iter().map(|a| a.id).collect();
    assert_eq!(ids, ["lcm", "pixel"]);
    assert_eq!(m.blocked(), [(sha('e'), "bad e".to_string())]);
    assert!(m.recipes().iter().any(|r| r.id == "reg-a"));

    // A changed add-on file: the whole list is ignored (recipes, add-ons and blocked hashes stay as they were).
    publish(&site, &["other", "lcm"], &["f"], true, true);
    let e = ovs_core::models::registry::refresh_with_key(&m, "https://reg.test", &k)
        .await
        .unwrap_err();
    assert!(e.contains("does not match"), "{e}");
    let ids: Vec<String> = m.verified_addons().into_iter().map(|a| a.id).collect();
    assert_eq!(ids, ["lcm", "pixel"]);
    assert_eq!(m.blocked(), [(sha('e'), "bad e".to_string())]);

    // A list from before add-ons leaves the add-ons and the blocked hashes alone.
    publish(&site, &[], &[], false, false);
    ovs_core::models::registry::refresh_with_key(&m, "https://reg.test", &k)
        .await
        .unwrap();
    assert_eq!(m.verified_addons().len(), 2);
    assert_eq!(m.blocked().len(), 1);

    // A list that has none: they go.
    publish(&site, &[], &[], false, true);
    ovs_core::models::registry::refresh_with_key(&m, "https://reg.test", &k)
        .await
        .unwrap();
    assert!(m.verified_addons().is_empty());
    assert!(m.blocked().is_empty());
}

/// Changes the served index and signs it again.
fn resign(site: &Site, change: impl FnOnce(&mut Value)) {
    let mut files = site.0.lock().unwrap();
    let mut index: Value = serde_json::from_slice(&files["/index.json"]).unwrap();
    change(&mut index);
    let bytes = serde_json::to_vec(&index).unwrap();
    let sig: String = key()
        .sign(&bytes)
        .to_bytes()
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect();
    files.insert("/index.json".into(), bytes);
    files.insert("/index.json.sig".into(), sig.into_bytes());
}

async fn refresh(m: &Models) -> Result<usize, String> {
    ovs_core::models::registry::refresh_with_key(
        m,
        "https://reg.test",
        &key().verifying_key().to_bytes(),
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn registry_refuses_a_bad_addon_id() {
    let tmp = Tmp::new("ovs-addons-");
    let site = Arc::new(Site(Default::default()));
    let m = models_with(&tmp, site.clone());
    publish(&site, &["lcm"], &[], false, true);
    resign(&site, |i| i["addons"][0]["id"] = json!("../evil"));
    let e = refresh(&m).await.unwrap_err();
    assert!(e.contains("bad id"), "{e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn registry_refuses_an_addon_file_that_is_not_its_id_json() {
    let tmp = Tmp::new("ovs-addons-");
    let site = Arc::new(Site(Default::default()));
    let m = models_with(&tmp, site.clone());
    for path in ["other.json", "blocked.json", "sub/lcm.json", ".lcm.json"] {
        publish(&site, &["lcm"], &[], false, true);
        resign(&site, |i| i["addons"][0]["files"][0]["path"] = json!(path));
        let e = refresh(&m).await.unwrap_err();
        assert!(e.contains("bad file"), "{path}: {e}");
    }
    assert!(m.verified_addons().is_empty());
    assert!(!m.paths.registry_addons().exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn registry_refuses_a_bad_blocked_hash_and_a_bad_addon_hash() {
    let tmp = Tmp::new("ovs-addons-");
    let site = Arc::new(Site(Default::default()));
    let m = models_with(&tmp, site.clone());
    publish(&site, &["lcm"], &["e"], false, true);
    resign(&site, |i| i["blocked"][0]["sha256"] = json!("not-a-hash"));
    let e = refresh(&m).await.unwrap_err();
    assert!(e.contains("bad blocked hash"), "{e}");
    publish(&site, &["lcm"], &[], false, true);
    resign(&site, |i| {
        i["addons"][0]["files"][0]["sha256"] = json!(sha('0'))
    });
    let e = refresh(&m).await.unwrap_err();
    assert!(e.contains("does not match"), "{e}");
    assert!(m.verified_addons().is_empty());
    assert!(m.blocked().is_empty());
    assert!(m.recipes().iter().all(|r| r.id != "reg-a"));
}

#[tokio::test(flavor = "multi_thread")]
async fn blocked_alone_keeps_the_verified_addons_and_addons_alone_keeps_the_blocked() {
    let tmp = Tmp::new("ovs-addons-");
    let site = Arc::new(Site(Default::default()));
    let m = models_with(&tmp, site.clone());
    publish(&site, &["lcm"], &["e"], false, true);
    refresh(&m).await.unwrap();
    // A list with `blocked` and no `addons`.
    resign(&site, |i| {
        i.as_object_mut().unwrap().remove("addons");
        i["blocked"] = json!([{"sha256": sha('d'), "why": "bad d"}]);
    });
    refresh(&m).await.unwrap();
    assert_eq!(m.verified_addons().len(), 1);
    assert_eq!(m.blocked(), [(sha('d'), "bad d".to_string())]);
    // And `addons` with no `blocked`.
    publish(&site, &["lcm", "pixel"], &[], false, true);
    resign(&site, |i| {
        i.as_object_mut().unwrap().remove("blocked");
    });
    refresh(&m).await.unwrap();
    assert_eq!(m.verified_addons().len(), 2);
    assert_eq!(m.blocked().len(), 1);
}

/// What an installed model was installed with is kept by its note, which cannot be read while the drive is away.
#[tokio::test]
async fn a_new_list_waits_while_the_drive_with_the_models_is_away() {
    let tmp = Tmp::new("ovs-addons-");
    let site = Arc::new(Site(Default::default()));
    let m = models_with(&tmp, site.clone());
    publish(&site, &["lcm"], &[], false, true);
    refresh(&m).await.unwrap();
    publish(&site, &["lcm", "pixel"], &[], false, true);
    let home = &m.paths.home;
    crate::model_folder::note(home, &home.join("gone"), "a1");
    assert!(refresh(&m).await.unwrap_err().contains("not there"));
    assert_eq!(m.verified_addons().len(), 1);
    std::fs::remove_file(home.join("models-folder.json")).unwrap();
    refresh(&m).await.unwrap();
    assert_eq!(m.verified_addons().len(), 2);
}

#[test]
fn verified_entries_must_be_pinned() {
    let tmp = Tmp::new("ovs-addons-");
    let m = models(&tmp);
    let dir = tmp.path().join("bundled addons");
    let good = |id: &str| {
        let mut a = record(id, "lora", "a/b", &sha('a'));
        a["source"] = json!("verified");
        a
    };
    put_json(&dir, "good.json", &good("good"));
    let mut v = good("no-rev");
    v.as_object_mut().unwrap().remove("revision");
    put_json(&dir, "no-rev.json", &v);
    let mut v = good("short-rev");
    v["revision"] = json!("main");
    put_json(&dir, "short-rev.json", &v);
    let mut v = good("no-sha");
    v["files"][0]["sha256"] = json!("abc");
    put_json(&dir, "no-sha.json", &v);
    let mut v = good("no-bytes");
    v["files"][0].as_object_mut().unwrap().remove("bytes");
    put_json(&dir, "no-bytes.json", &v);
    let mut v = good("bad-kind");
    v["kind"] = json!("embedding");
    put_json(&dir, "bad-kind.json", &v);
    let mut v = good("no-base");
    v["base"] = json!([]);
    put_json(&dir, "no-base.json", &v);
    // An entry of the verified list says it is one, and every file it pins has a size.
    let mut v = good("not-verified");
    v["source"] = json!("huggingface");
    put_json(&dir, "not-verified.json", &v);
    let mut v = good("zero-bytes");
    v["files"][0]["bytes"] = json!(0);
    put_json(&dir, "zero-bytes.json", &v);
    let ids: Vec<String> = m.verified_addons().into_iter().map(|a| a.id).collect();
    assert_eq!(ids, ["good"]);
}

/// The models list says which kinds of add-on a family model takes (the studio's family picker reads it).
#[tokio::test]
async fn models_list_carries_what_a_family_takes() {
    let tmp = Tmp::new("ovs-addons-");
    let m = models(&tmp);
    generated_family(&m, "g-xl", Some("StableDiffusionXLPipeline"), "s/xl");
    generated_family(&m, "g-sana", Some("SanaPipeline"), "n/sana");
    let (_, list) = m.list().await;
    let json = serde_json::to_value(&list).unwrap();
    let of = |id: &str| {
        json.as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(
        of("g-xl")["addons"],
        json!({"base": ["s/xl"], "lora": true, "controlnet": true, "ipadapter": true})
    );
    assert_eq!(
        of("g-sana")["addons"],
        json!({"base": ["n/sana"], "lora": false, "controlnet": false, "ipadapter": false})
    );
}

/// The entries the app ships (`addons/*.json`, Decision 4): each is pinned, hashed, and keeps to what the installer
/// downloads; the verified list loads every one of them.
#[test]
fn bundled_entries_are_well_formed() {
    let dir = repo_root().join("addons");
    let is_hex =
        |s: &str, n: usize| s.len() == n && s.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'));
    let bases = [
        "stabilityai/stable-diffusion-xl-base-1.0",
        "Qwen/Qwen-Image",
        "Tongyi-MAI/Z-Image-Turbo",
    ];
    let mut ids = Vec::new();
    for e in std::fs::read_dir(&dir).unwrap() {
        let path = e.unwrap().path();
        if path.extension().and_then(|x| x.to_str()) != Some("json")
            || path.file_name().unwrap() == "blocked.json"
        {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let a: Addon = serde_json::from_slice(&std::fs::read(&path).unwrap())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            format!("{}.json", a.id),
            name,
            "{name}: id is the file name"
        );
        assert!(!a.name.is_empty(), "{name}: a name");
        let rid = a.repo.as_deref().unwrap_or_default();
        assert!(
            a.id == hf_addon_id(rid, None)
                || a.weight
                    .as_deref()
                    .is_some_and(|w| a.id == hf_addon_id(rid, Some(w))),
            "{name}: id follows hf_addon_id"
        );
        assert_eq!(
            a.source,
            ovs_core::models::addons::AddonSource::Verified,
            "{name}"
        );
        assert!(
            !a.base.is_empty() && a.base.iter().all(|b| bases.contains(&b.as_str())),
            "{name}: base {:?}",
            a.base
        );
        let repo = a
            .repo
            .as_deref()
            .unwrap_or_else(|| panic!("{name}: a repo"));
        assert_eq!(
            a.page.as_deref(),
            Some(format!("https://huggingface.co/{repo}").as_str()),
            "{name}"
        );
        assert!(
            is_hex(a.revision.as_deref().unwrap_or(""), 40),
            "{name}: a full commit"
        );
        assert!(!a.files.is_empty(), "{name}: files");
        for f in &a.files {
            assert!(is_hex(&f.sha256, 64), "{name}: {} sha256", f.path);
            assert!(f.bytes > 0, "{name}: {} bytes", f.path);
            let p = f.path.to_lowercase();
            assert!(
                p.ends_with(".safetensors") || p.ends_with("config.json"),
                "{name}: {} is neither .safetensors nor config.json",
                f.path
            );
        }
        let has = |p: &str| a.files.iter().any(|f| f.path == p);
        match a.kind {
            AddonKind::Lora => {
                let w = a
                    .weight
                    .as_deref()
                    .unwrap_or_else(|| panic!("{name}: a weight"));
                assert!(has(w) && w.ends_with(".safetensors"), "{name}: weight {w}");
                assert!(
                    a.files.len() == 1
                        && a.files.iter().map(|f| f.bytes).sum::<u64>() <= 2_000_000_000
                );
            }
            AddonKind::Controlnet => {
                assert!(
                    a.files.iter().any(|f| f.path == "config.json"),
                    "{name}: config.json"
                );
                assert!(
                    a.class.as_deref().is_some_and(|c| c.ends_with("Model")),
                    "{name}: class"
                );
                assert!(a.files.iter().map(|f| f.bytes).sum::<u64>() <= 8_000_000_000);
            }
            AddonKind::Ipadapter => {
                let w = a
                    .weight
                    .as_deref()
                    .unwrap_or_else(|| panic!("{name}: a weight"));
                let enc = a
                    .encoder
                    .as_deref()
                    .unwrap_or_else(|| panic!("{name}: an encoder"));
                assert!(has(w), "{name}: weight {w}");
                assert!(
                    a.files
                        .iter()
                        .any(|f| f.path.starts_with(&format!("{enc}/"))),
                    "{name}: encoder files"
                );
                assert!(a.files.iter().map(|f| f.bytes).sum::<u64>() <= 6_000_000_000);
            }
        }
        assert!(
            !a.licence.is_empty() && a.licence != "unknown",
            "{name}: licence"
        );
        assert!(!a.adult, "{name}: not adult");
        ids.push(a.id);
    }
    assert!(
        ids.len() >= 13,
        "the first verified list holds 13 entries, found {ids:?}"
    );
    ids.sort();
    let tmp = Tmp::new("ovs-addons-");
    let m = models(&tmp).with_addons_dir(dir);
    let loaded: Vec<String> = m.verified_addons().into_iter().map(|a| a.id).collect();
    assert_eq!(
        loaded, ids,
        "every bundled entry loads (none dropped as not pinned)"
    );
}
