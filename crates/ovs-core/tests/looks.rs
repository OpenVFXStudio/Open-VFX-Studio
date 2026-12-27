//! Looks (stage 3b, Decisions 1 and 6): a named set of ingredients kept per user in `<home>/looks/<id>/look.json`,
//! saved from a recipe card (`POST /api/looks {from: {asset}, name}`) or from ingredients (`{name, model, addons,
//! style, references, defaults}`), listed (`GET /api/looks`) and deleted by the user only (`DELETE /api/looks/{id}`).
//! Pictures are copied into the look's folder, so a look outlives the project it came from; saving a name again needs
//! `overwrite: true` and keeps the old version. The home, the project and the names carry spaces and Korean.
use crate::common;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::{Value, json};

/// A 1×1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

const MODEL: &str = "z-image-turbo";
const BASE: &str = "Tongyi-MAI/Z-Image-Turbo";
const SHA: &str = "1111111111111111111111111111111111111111111111111111111111111111";

/// The bytes of picture `name`: a PNG with the name after its end, so each copy can be told apart.
fn png(name: &str) -> Vec<u8> {
    let mut b = PNG.to_vec();
    b.extend_from_slice(name.as_bytes());
    b
}

fn put_addon(home: &Path, id: &str, kind: &str) {
    let v = json!({
        "id": id, "name": format!("Name of {id}"), "kind": kind, "base": [BASE], "source": "huggingface",
        "repo": "org/name", "revision": "f332072aa78be7aecdf3ee76d5c247082da564a6",
        "files": [{"path": "a.safetensors", "sha256": SHA, "bytes": 1000}],
        "weight": "a.safetensors", "licence": "apache-2.0", "adult": false, "trigger": [], "installedAt": 1
    });
    let dir = home.join("addons").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("addon.json"), v.to_string()).unwrap();
}

/// An image asset `id` at `media/<file>` with `meta`.
fn picture(id: &str, file: &str, meta: Value) -> Value {
    json!({
        "id": id, "path": format!("media/{file}"), "kind": "image", "durationFrames": 1, "srcFps": 30,
        "width": 1, "height": 1, "hasAudio": false, "vfr": false, "proxy": null, "meta": meta
    })
}

/// The card of `out`: z-image with a LoRA, a pose ControlNet guided by `map` and an IP-Adapter given `ref`.
fn card() -> Value {
    json!({
        "v": 1, "model": MODEL, "modelName": "Z-Image Turbo", "family": "z-image-turbo", "familyVersion": "abcdef012345",
        "variants": {"transformer": "bf16"}, "quality": "balanced",
        "addons": [
            {"id": "style", "kind": "lora", "strength": 0.7},
            {"id": "openpose", "kind": "controlnet", "strength": 0.8, "image": "map", "start": 0.0, "end": 0.9},
            {"id": "face", "kind": "ipadapter", "strength": 0.5, "image": "ref"}
        ],
        "inputs": {"prompt": "a neon city", "aspect": "16:9", "seed": 4242},
        "seed": 4242, "size": {"width": 1, "height": 1},
        "engine": {"ovs": "0.0.0"}, "at": 1
    })
}

struct Bench {
    core: Core,
    proj: PathBuf,
}

impl Bench {
    fn home(&self) -> &Path {
        self.core.home.path()
    }
    fn looks(&self) -> PathBuf {
        self.home().join("looks")
    }
    async fn save(&self, body: Value) -> Resp {
        self.core.post("/api/looks", body).await
    }
    async fn list(&self) -> Vec<Value> {
        let r = self.core.get("/api/looks").await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json().as_array().unwrap().clone()
    }
}

/// A core on a home named with a space and Korean; the add-ons `style` (LoRA), `openpose` (ControlNet) and `face`
/// (IP-Adapter) installed; a project in `내 프로젝트` holding the picture `ref`, the pose map `map` made from it, the
/// generated picture `out` (with [`card`]) and the plain picture `plain` (no card).
async fn bench() -> Bench {
    let core = Core::boot_with(Boot {
        home_prefix: Some("ovs-home 홈 룩-"),
        ..Default::default()
    })
    .await;
    crate::common::put_z_image(core.home.path());
    put_addon(core.home.path(), "style", "lora");
    put_addon(core.home.path(), "openpose", "controlnet");
    put_addon(core.home.path(), "face", "ipadapter");
    let proj = core.tmp.path().join("내 프로젝트");
    let r = core
        .post(
            "/api/project/create",
            json!({"dir": proj.to_string_lossy(), "name": "P"}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let media = proj.join("media");
    std::fs::create_dir_all(&media).unwrap();
    for f in ["ref.png", "map.png", "out.png", "plain.png"] {
        std::fs::write(media.join(f), png(f)).unwrap();
    }
    let mut map = picture("map", "map.png", json!({}));
    map["role"] = json!("control");
    map["of"] = json!("ref");
    let r = core
        .post(
            "/api/ops",
            json!({"actor": human(), "ops": [
                {"op": "addAsset", "asset": picture("ref", "ref.png", json!({}))},
                {"op": "addAsset", "asset": map},
                {"op": "addAsset", "asset": picture("out", "out.png", json!({"recipe": card()}))},
                {"op": "addAsset", "asset": picture("plain", "plain.png", json!({}))}
            ]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    Bench { core, proj }
}

/// The bytes of `file` in look `id`'s folder; the file must be a plain file inside the folder.
fn look_file(b: &Bench, id: &str, file: &str) -> Vec<u8> {
    assert!(
        !file.contains(['/', '\\']) && !file.starts_with('.'),
        "a look's file is a plain name: {file}"
    );
    std::fs::read(b.looks().join(id).join(file)).unwrap()
}

#[tokio::test]
async fn saves_a_look_from_a_card() {
    let b = bench().await;
    // Agents and people save looks alike.
    let r = b
        .save(json!({"from": {"asset": "out"}, "name": "Neon", "actor": agent()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let l = r.json();
    assert_eq!(l["id"], "neon");
    assert_eq!(l["name"], "Neon");
    assert_eq!(l["version"], 1);
    assert_eq!(l["model"], MODEL);
    assert_eq!(
        l["addons"],
        json!([
            {"id": "style", "strength": 0.7},
            {"id": "openpose", "strength": 0.8, "start": 0.0, "end": 0.9},
            {"id": "face", "strength": 0.5}
        ])
    );
    assert_eq!(l["style"], json!({}));
    // The prompt and seed are the run's own, never a look's.
    assert_eq!(l["defaults"], json!({"aspect": "16:9"}));
    assert_eq!(l["from"], json!({"asset": "out"}));
    assert!(l["at"].as_i64().unwrap() > 0);
    let refs = l["references"].as_array().unwrap();
    assert_eq!(refs.len(), 2, "{l}");
    assert_eq!(refs[0]["kind"], "control");
    assert_eq!(refs[0]["addon"], "openpose");
    assert_eq!(refs[1]["kind"], "reference");
    assert_eq!(refs[1]["addon"], "face");
    assert_eq!(
        look_file(&b, "neon", refs[0]["file"].as_str().unwrap()),
        png("map.png")
    );
    assert_eq!(
        look_file(&b, "neon", refs[1]["file"].as_str().unwrap()),
        png("ref.png")
    );
    let preview = l["preview"].as_str().unwrap();
    assert!(preview.ends_with(".png"), "{preview}");
    assert_eq!(look_file(&b, "neon", preview), png("out.png"));
    // On disk as the answer says.
    let on_disk: Value =
        serde_json::from_slice(&std::fs::read(b.looks().join("neon").join("look.json")).unwrap())
            .unwrap();
    assert_eq!(on_disk["references"], l["references"]);
    assert_eq!(on_disk["version"], 1);

    // Review Focus 3: the pictures were copied, so the look outlives its project (another project opened, this one
    // deleted).
    let mut b = b;
    let other = b.core.tmp.path().join("다른 프로젝트");
    let r = b
        .core
        .post(
            "/api/project/create",
            json!({"dir": other.to_string_lossy(), "name": "Q"}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    std::fs::remove_dir_all(&b.proj).unwrap();
    let list = b.list().await;
    let neon = list.iter().find(|x| x["id"] == "neon").unwrap();
    for r in neon["references"].as_array().unwrap() {
        assert!(!look_file(&b, "neon", r["file"].as_str().unwrap()).is_empty());
    }
    assert_eq!(look_file(&b, "neon", preview), png("out.png"));
    b.core.close().await;
}

#[tokio::test]
async fn refuses_a_card_it_cannot_read() {
    let b = bench().await;
    let r = b
        .save(json!({"from": {"asset": "plain"}, "name": "Plain"}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(r.json()["error"]["code"], "NoRecipe", "{}", r.text());
    let r = b
        .save(json!({"from": {"asset": "nope"}, "name": "Nope"}))
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
    // Neither left a folder behind.
    assert!(b.list().await.is_empty());
    let left: Vec<_> = std::fs::read_dir(b.looks())
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| !n.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
}

#[tokio::test]
async fn saves_a_look_from_ingredients() {
    let b = bench().await;
    let r = b
        .save(json!({
            "name": "Watercolor", "model": MODEL,
            "addons": [{"id": "style", "strength": 1.2}, {"id": "face"}, {"id": "openpose"}],
            "style": {"before": "watercolor painting of", "after": "soft light"},
            "references": ["ref", {"asset": "map"}],
            "defaults": {"aspect": "1:1", "prompt": "dropped", "seed": 7},
            "actor": agent()
        }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let l = r.json();
    assert_eq!(l["id"], "watercolor");
    assert_eq!(l["version"], 1);
    // An add-on given no strength keeps its default (an IP-Adapter's 0.6, a ControlNet's 0.8).
    assert_eq!(
        l["addons"],
        json!([{"id": "style", "strength": 1.2}, {"id": "face", "strength": 0.6}, {"id": "openpose", "strength": 0.8}])
    );
    assert_eq!(
        l["style"],
        json!({"before": "watercolor painting of", "after": "soft light"})
    );
    assert_eq!(l["defaults"], json!({"aspect": "1:1"}));
    assert!(l.get("from").is_none_or(Value::is_null), "{l}");
    let refs = l["references"].as_array().unwrap();
    // `ref` goes to the one IP-Adapter; the pose map (a control picture) to the one ControlNet.
    assert_eq!(refs[0]["kind"], "reference");
    assert_eq!(refs[0]["addon"], "face");
    assert_eq!(refs[1]["kind"], "control");
    assert_eq!(refs[1]["addon"], "openpose");
    assert_eq!(
        look_file(&b, "watercolor", refs[0]["file"].as_str().unwrap()),
        png("ref.png")
    );
    assert_eq!(
        look_file(&b, "watercolor", refs[1]["file"].as_str().unwrap()),
        png("map.png")
    );
    // No card to take a preview from: the first reference picture is the preview.
    assert_eq!(l["preview"], refs[0]["file"], "{l}");
    // Nothing is left in the looks folder but the look.
    assert!(!b.looks().join(".partial").exists());
    // Without references there is no preview (the studio shows the model's name).
    let r = b.save(json!({"name": "Plain", "model": MODEL})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.json().get("preview").is_none_or(Value::is_null));
}

/// What a look shows is what it runs: a reference picture must go to an add-on of the look. One no ControlNet or
/// IP-Adapter among the add-ons takes, one two could take (not named), or a second for an add-on that has one, is
/// refused, saying which.
#[tokio::test]
async fn a_reference_no_addon_takes_is_refused() {
    let b = bench().await;
    put_addon(b.home(), "face-2", "ipadapter");
    let cases = [
        // No add-on at all takes a picture.
        (
            json!({"name": "A", "model": MODEL, "references": ["ref"]}),
            "references[0]",
        ),
        // A LoRA does not; a ControlNet does not take a plain picture by itself.
        (
            json!({"name": "A", "model": MODEL, "addons": [{"id": "style"}, {"id": "openpose"}], "references": ["ref"]}),
            "references[0]",
        ),
        // Two IP-Adapters could: name one.
        (
            json!({"name": "A", "model": MODEL, "addons": [{"id": "face"}, {"id": "face-2"}], "references": ["ref"]}),
            "references[0]",
        ),
        // One add-on takes one picture.
        (
            json!({"name": "A", "model": MODEL, "addons": [{"id": "face"}], "references": ["ref", "plain"]}),
            "references[1]",
        ),
        (
            json!({"name": "A", "model": MODEL, "addons": [{"id": "face"}],
                   "references": [{"asset": "ref", "addon": "face"}, {"asset": "plain", "addon": "face"}]}),
            "references[1]",
        ),
    ];
    for (body, field) in cases {
        let r = b.save(body.clone()).await;
        assert_eq!(r.status, 400, "{body}: {}", r.text());
        assert!(
            r.text().contains(field) && r.text().contains("addon"),
            "{body}: the answer names {field}: {}",
            r.text()
        );
    }
    assert!(b.list().await.is_empty());
    // Two IP-Adapters with the picture named for one: saved.
    let r = b
        .save(
            json!({"name": "A", "model": MODEL, "addons": [{"id": "face"}, {"id": "face-2"}],
                     "references": [{"asset": "ref", "addon": "face-2"}]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["references"][0]["addon"], "face-2");
}

/// Saving and renaming looks are agents' edits too: after the user's Stop they wait like the others; and the studio
/// hears of every save, rename and removal (`{type: "looks"}`), wherever it was made.
#[tokio::test]
async fn saves_and_renames_wait_after_stop_and_the_studio_hears_of_them() {
    let b = bench().await;
    let mut ev = b.core.events().await;
    let r = b
        .save(json!({"name": "Neon", "model": MODEL, "actor": agent()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    ev.wait_for(|v| v["type"] == "looks").await;
    let r = b
        .core
        .post(
            "/api/looks/neon/rename",
            json!({"name": "Neon 2", "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    ev.wait_for(|v| v["type"] == "looks").await;
    let r = b
        .core
        .api("DELETE", "/api/looks/neon", Some(json!({"actor": human()})))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    ev.wait_for(|v| v["type"] == "looks").await;

    let r = b.save(json!({"name": "Amber", "model": MODEL})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        b.core.post("/api/agent-work/stop", json!({})).await.status,
        200
    );
    let r = b
        .save(json!({"name": "Ink", "model": MODEL, "actor": agent()}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let r = b
        .core
        .post(
            "/api/looks/amber/rename",
            json!({"name": "Gold", "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    // The user still can.
    let r = b
        .core
        .post(
            "/api/looks/amber/rename",
            json!({"name": "Gold", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let names: Vec<Value> = b.list().await.iter().map(|l| l["name"].clone()).collect();
    assert_eq!(names, [json!("Gold")]);
}

#[tokio::test]
async fn refuses_ingredients_that_do_not_fit() {
    let b = bench().await;
    let cases = [
        (json!({"name": "A", "model": "no-such-model"}), "model"),
        (
            json!({"name": "A", "model": MODEL, "addons": [{"id": "not-installed"}]}),
            "addons",
        ),
        (
            json!({"name": "A", "model": MODEL, "addons": [{"id": "style", "weight": 1}]}),
            "addons",
        ),
        (
            json!({"name": "A", "model": MODEL, "references": ["missing"]}),
            "references",
        ),
        (
            json!({"name": "A", "model": MODEL, "defaults": {"steps": 4}}),
            "defaults",
        ),
        (
            json!({"name": "A", "model": MODEL, "style": {"middle": "x"}}),
            "style",
        ),
        (json!({"name": "  ", "model": MODEL}), "name"),
        (
            json!({"name": "A", "model": MODEL, "from": {"asset": "out"}}),
            "from",
        ),
    ];
    for (body, field) in cases {
        let r = b.save(body.clone()).await;
        assert!(
            r.status == 400 || r.status == 404,
            "{body}: {} {}",
            r.status,
            r.text()
        );
        assert!(
            r.text().contains(field),
            "{body}: the answer names {field}: {}",
            r.text()
        );
    }
    assert!(b.list().await.is_empty());
}

#[tokio::test]
async fn saving_a_name_again_needs_overwrite_and_keeps_the_old_version() {
    let b = bench().await;
    let r = b
        .save(json!({"from": {"asset": "out"}, "name": "Neon"}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let v1 = r.json();
    // The same name (any case, spaces around) is the same look: refused without overwrite.
    let r = b
        .save(json!({"name": " neon ", "model": MODEL, "defaults": {"aspect": "1:1"}}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let e = r.json();
    assert_eq!(e["error"]["code"], "LookExists", "{e}");
    assert_eq!(e["error"]["look"], "neon", "{e}");
    assert_eq!(e["error"]["version"], 1, "{e}");
    // With overwrite: version 2, the first kept as versions/1.json with its pictures.
    let r = b
        .save(json!({
            "name": " neon ", "model": MODEL, "defaults": {"aspect": "1:1"}, "references": ["plain"],
            "addons": [{"id": "face"}], "overwrite": true
        }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let v2 = r.json();
    assert_eq!(v2["id"], "neon");
    assert_eq!(v2["version"], 2);
    // The name stays as first given (the look's identity); the new ingredients replace the old.
    assert_eq!(v2["name"], "Neon");
    assert_eq!(v2["defaults"], json!({"aspect": "1:1"}));
    let old: Value = serde_json::from_slice(
        &std::fs::read(b.looks().join("neon").join("versions").join("1.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(old["version"], 1);
    assert_eq!(old["references"], v1["references"]);
    for r in old["references"].as_array().unwrap() {
        assert!(!look_file(&b, "neon", r["file"].as_str().unwrap()).is_empty());
    }
    assert_eq!(
        look_file(&b, "neon", old["preview"].as_str().unwrap()),
        png("out.png")
    );
    let new_ref = v2["references"][0]["file"].as_str().unwrap();
    assert_eq!(look_file(&b, "neon", new_ref), png("plain.png"));
    assert!(
        old["references"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["file"] != new_ref),
        "a new version never overwrites an old version's picture"
    );
    // The list shows the latest and the versions kept.
    let list = b.list().await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["version"], 2);
    assert_eq!(list[0]["versions"], json!([1, 2]));
    // A third save: versions/2.json beside 1.
    let r = b
        .save(json!({"from": {"asset": "out"}, "name": "Neon", "overwrite": true}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["version"], 3);
    assert!(
        b.looks()
            .join("neon")
            .join("versions")
            .join("2.json")
            .is_file()
    );
    assert_eq!(b.list().await[0]["versions"], json!([1, 2, 3]));
}

#[tokio::test]
async fn ids_are_safe_slugs_of_the_name() {
    let b = bench().await;
    let mut ids = Vec::new();
    // Review Focus 5: Korean and spaces; collisions of other names with the same slug get -2, -3.
    for name in [
        "수채화 스타일",
        "수채화 풍경",
        "Neon Nights",
        "neon nights!",
        "NEON  nights?",
        "con",
        "../../etc",
        "밤 ✨ Neon",
    ] {
        let r = b.save(json!({"name": name, "model": MODEL})).await;
        assert_eq!(r.status, 200, "{name}: {}", r.text());
        let l = r.json();
        assert_eq!(l["name"], name.trim());
        ids.push(l["id"].as_str().unwrap().to_string());
    }
    for id in &ids {
        assert!(
            id.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                && !id.starts_with('-')
                && !id.ends_with('-')
                && (1..=48).contains(&id.len()),
            "{id} is a safe slug"
        );
        assert!(b.looks().join(id).join("look.json").is_file(), "{id}");
    }
    assert_eq!(
        ids,
        [
            "look",
            "look-2",
            "neon-nights",
            "neon-nights-2",
            "neon-nights-3",
            "con-look",
            "etc",
            "neon"
        ]
    );
    // Nothing was written outside the looks folder.
    let names: Vec<String> = std::fs::read_dir(b.looks())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| !n.starts_with('.'))
        .collect();
    assert_eq!(names.len(), ids.len(), "{names:?}");
    assert!(!b.home().join("etc").exists());
}

#[tokio::test]
async fn only_the_user_deletes_a_look() {
    let mut b = bench().await;
    let r = b
        .save(json!({"from": {"asset": "out"}, "name": "Neon"}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = b
        .core
        .api("DELETE", "/api/looks/neon", Some(json!({"actor": agent()})))
        .await;
    assert_eq!(r.status, 403, "{}", r.text());
    assert!(b.looks().join("neon").join("look.json").is_file());
    let r = b
        .core
        .api("DELETE", "/api/looks/nope", Some(json!({"actor": human()})))
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
    let r = b
        .core
        .api("DELETE", "/api/looks/..", Some(json!({"actor": human()})))
        .await;
    assert!(r.status == 400 || r.status == 404, "{}", r.text());
    let r = b
        .core
        .api("DELETE", "/api/looks/neon", Some(json!({"actor": human()})))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json(), json!({"removed": "neon"}));
    assert!(!b.looks().join("neon").exists());
    assert!(b.list().await.is_empty());
    // A deleted look's id is never given again: a project that pinned it must not run another look by that id.
    let r = b.save(json!({"name": "Neon", "model": MODEL})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["id"], "neon-2");
    assert_eq!(r.json()["version"], 1);
    let r = b
        .core
        .api(
            "DELETE",
            "/api/looks/neon-2",
            Some(json!({"actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = b.save(json!({"name": "Neon", "model": MODEL})).await;
    assert_eq!(r.json()["id"], "neon-3");
    // The ids given out are kept beside the looks, not as one; nothing else is left behind.
    let names: Vec<String> = std::fs::read_dir(b.looks())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n != ".retired")
        .collect();
    assert_eq!(names, ["neon-3"]);
    assert_eq!(b.list().await.len(), 1);
    b.core.close().await;
}

#[tokio::test]
async fn lists_looks_and_skips_records_it_cannot_trust() {
    let b = bench().await;
    for name in ["Neon", "Amber"] {
        let r = b.save(json!({"name": name, "model": MODEL})).await;
        assert_eq!(r.status, 200, "{}", r.text());
    }
    // A record naming a file outside its folder, one with another id than its folder, and junk: not listed.
    for (dir, rec) in [
        (
            "evil",
            json!({"id": "evil", "name": "Evil", "version": 1, "model": MODEL, "addons": [], "style": {},
                   "references": [{"file": "../../secret.png", "kind": "reference"}], "defaults": {}, "at": 1}),
        ),
        (
            "other",
            json!({"id": "neon", "name": "Other", "version": 1, "model": MODEL, "addons": [], "style": {},
                   "references": [], "defaults": {}, "at": 1}),
        ),
    ] {
        let d = b.looks().join(dir);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("look.json"), rec.to_string()).unwrap();
    }
    let d = b.looks().join("junk");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("look.json"), "not json").unwrap();
    let list = b.list().await;
    let ids: Vec<&str> = list.iter().map(|l| l["id"].as_str().unwrap()).collect();
    // By name.
    assert_eq!(ids, ["amber", "neon"]);
    assert_eq!(list[0]["versions"], json!([1]));
    assert_eq!(list[0]["model"], MODEL);
}

#[tokio::test]
async fn rename_changes_the_name_only() {
    let b = bench().await;
    let r = b
        .save(json!({"from": {"asset": "out"}, "name": "Neon"}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = b
        .save(json!({"from": {"asset": "out"}, "name": "Neon", "overwrite": true}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = b.save(json!({"name": "Pastel", "model": MODEL})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let before = b
        .list()
        .await
        .into_iter()
        .find(|l| l["id"] == "neon")
        .unwrap();
    // The id, the version and the ingredients stay; the name (with a space and Korean) is the new one, the kept
    // versions' too.
    let r = b
        .core
        .post(
            "/api/looks/neon/rename",
            json!({"name": "  네온 밤 Night ", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let l = r.json();
    assert_eq!(l["id"], "neon");
    assert_eq!(l["name"], "네온 밤 Night");
    assert_eq!(l["version"], 2);
    assert_eq!(l["versions"], json!([1, 2]));
    let mut want = before.clone();
    want["name"] = json!("네온 밤 Night");
    let after = b
        .list()
        .await
        .into_iter()
        .find(|l| l["id"] == "neon")
        .unwrap();
    assert_eq!(after, want);
    let old: Value = serde_json::from_slice(
        &std::fs::read(b.looks().join("neon").join("versions").join("1.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(old["name"], "네온 밤 Night");
    assert_eq!(old["version"], 1);
    // Its own name in another case is fine; another look's name is refused.
    let r = b
        .core
        .post("/api/looks/neon/rename", json!({"name": "네온 밤 NIGHT"}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = b
        .core
        .post("/api/looks/neon/rename", json!({"name": " pastel"}))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    let e = r.json();
    assert_eq!(e["error"]["code"], "LookExists", "{e}");
    assert_eq!(e["error"]["look"], "pastel", "{e}");
    // A bad name, an unknown look, an unknown key.
    let r = b
        .core
        .post("/api/looks/neon/rename", json!({"name": "  "}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = b
        .core
        .post("/api/looks/nope/rename", json!({"name": "X"}))
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
    let r = b
        .core
        .post("/api/looks/neon/rename", json!({"name": "X", "id": "y"}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(b.list().await.len(), 2);
}
