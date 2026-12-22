//! Effect pages in the core (stage 3): the catalog of built-in, kept and project effects (`GET /api/effects`), a
//! page's source, copying a built-in or kept effect into the project (`use`: the same bytes are reused, other bytes
//! take `<name>-2`), writing a page (`write`), keeping one for every project (`<home>/effects/<id>/`) and removing a
//! kept one (the user only), and the `effect` event when a file under `effects/` changes on disk.
//!
//! The built-ins come from a test playbooks folder; the home and the projects are temporary, the project folder and
//! file names carry spaces and Korean. Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages (Task 4).
use crate::common;

use std::path::PathBuf;

use common::*;
use serde_json::{Value, json};

const VIGNETTE: &str = "<!-- ovs-effect: {\"title\":\"Vignette\",\"about\":\"Darker corners.\",\"settings\":[{\"name\":\"amount\",\"kind\":\"number\",\"min\":0,\"max\":1,\"default\":0.5}],\"ko\":{\"title\":\"비네트\",\"about\":\"어두운 모서리.\",\"labels\":{\"amount\":\"세기\"}}} -->\n<script>ovs.shader({glsl: 'void main(){ ovs_color = texture(ovs_input, ovs_uv); }'})</script>\n";
const GRAIN: &str = "<!-- ovs-effect: {\"title\":\"Film grain\",\"about\":\"Grain.\",\"settings\":[],\"alpha\":true} -->\n<script src=\"noise.js\"></script>\n";

fn page(title: &str) -> String {
    format!(
        "<!-- ovs-effect: {{\"title\":\"{title}\",\"about\":\"A test.\",\"settings\":[{{\"name\":\"amount\",\"kind\":\"number\",\"min\":0,\"max\":2,\"default\":1}}]}} -->\n<p>{title}</p>\n"
    )
}

/// A playbooks folder with `effects/`: vignette (a file), grain (a folder), broken (no header).
fn playbooks() -> Tmp {
    let t = Tmp::new("ovs-playbooks-");
    let fx = t.path().join("effects");
    std::fs::create_dir_all(fx.join("grain")).unwrap();
    std::fs::write(fx.join("vignette.html"), VIGNETTE).unwrap();
    std::fs::write(fx.join("grain").join("index.html"), GRAIN).unwrap();
    std::fs::write(fx.join("grain").join("noise.js"), "// noise\n").unwrap();
    std::fs::write(fx.join("broken.html"), "<p>no header</p>\n").unwrap();
    t
}

struct Fx {
    core: Core,
    _playbooks: Tmp,
}

impl Fx {
    async fn boot() -> Fx {
        let playbooks = playbooks();
        let core = Core::boot_with(Boot {
            playbooks: Some(playbooks.path().to_path_buf()),
            ..Default::default()
        })
        .await;
        Fx {
            core,
            _playbooks: playbooks,
        }
    }

    /// Creates (and opens) a project in a folder `효과 테스트` under a fresh folder.
    async fn project(&self) -> PathBuf {
        let dir = self
            .core
            .tmp
            .path()
            .join(format!("{:06x}", fastrand::u32(..0xffffff)))
            .join("효과 테스트");
        let r = self
            .core
            .post(
                "/api/project/create",
                json!({ "dir": dir, "name": "Effects" }),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        dir
    }

    async fn catalog(&self) -> Value {
        let r = self.core.get("/api/effects").await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    }

    async fn use_effect(&self, what: &str) -> Value {
        let r = self
            .core
            .post("/api/effects/use", json!({ "use": what, "actor": agent() }))
            .await;
        assert_eq!(r.status, 200, "{what}: {}", r.text());
        r.json()
    }

    async fn write(&self, path: &str, source: &str) -> Resp {
        self.core
            .post(
                "/api/effects/write",
                json!({ "path": path, "source": source, "actor": agent() }),
            )
            .await
    }

    async fn keep(&self, path: &str, actor: Value) -> Value {
        let r = self
            .core
            .post("/api/effects/keep", json!({ "path": path, "actor": actor }))
            .await;
        assert_eq!(r.status, 200, "{path}: {}", r.text());
        r.json()
    }

    fn effects_dir(&self) -> PathBuf {
        self.core.home.path().join("effects")
    }
}

fn named<'a>(cards: &'a Value, name: &str) -> &'a Value {
    cards
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("no card {name} in {cards}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_catalog_lists_built_in_kept_and_project_effects() {
    let fx = Fx::boot().await;
    let none = fx.catalog().await;
    assert_eq!(none["project"], json!([]), "no project open: none of its");
    let builtin = &none["builtin"];
    let v = named(builtin, "vignette");
    assert_eq!(v["use"], "builtin:vignette");
    assert_eq!(v["title"], "Vignette");
    assert_eq!(v["about"], "Darker corners.");
    assert_eq!(v["settings"][0]["name"], "amount");
    assert_eq!(v["alpha"], false);
    assert_eq!(v["ko"]["title"], "비네트");
    assert!(v.get("error").is_none());
    let g = named(builtin, "grain");
    assert_eq!(g["use"], "builtin:grain");
    assert_eq!(g["alpha"], true);
    let b = named(builtin, "broken");
    assert!(
        b["error"].as_str().unwrap().contains("first line"),
        "a page whose header fails is listed with the message: {b}"
    );
    assert_eq!(none["kept"], json!([]));

    let dir = fx.project().await;
    std::fs::create_dir_all(dir.join("effects").join("물결")).unwrap();
    std::fs::write(dir.join("effects").join("글리치 효과.html"), page("Glitch")).unwrap();
    std::fs::write(
        dir.join("effects").join("물결").join("index.html"),
        page("Ripple"),
    )
    .unwrap();
    std::fs::write(dir.join("effects").join("notes.txt"), "not an effect").unwrap();
    let c = fx.catalog().await;
    let p = c["project"].as_array().unwrap();
    assert_eq!(p.len(), 2, "{p:?}");
    let glitch = named(&c["project"], "글리치 효과");
    assert_eq!(glitch["use"], "effects/글리치 효과.html");
    assert_eq!(glitch["path"], "effects/글리치 효과.html");
    assert_eq!(glitch["title"], "Glitch");
    let ripple = named(&c["project"], "물결");
    assert_eq!(ripple["use"], "effects/물결");
    assert_eq!(ripple["path"], "effects/물결");

    let s = fx
        .core
        .get(&format!("/api/effects/source?use={}", enc("effects/물결")))
        .await;
    assert_eq!(s.status, 200, "{}", s.text());
    assert_eq!(s.json()["source"], page("Ripple"));
    let s = fx.core.get("/api/effects/source?use=builtin:grain").await;
    assert_eq!(s.json()["source"], GRAIN);
    for bad in [
        "builtin:nope",
        "builtin:..%2Fx",
        "effects/none.html",
        "kept:none",
        "scenes/a.html",
    ] {
        let r = fx.core.get(&format!("/api/effects/source?use={bad}")).await;
        assert!(
            r.status == 404 || r.status == 400,
            "{bad}: {} {}",
            r.status,
            r.text()
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn using_a_built_in_copies_it_once_and_other_bytes_take_a_new_name() {
    let fx = Fx::boot().await;
    let dir = fx.project().await;
    let mut ev = fx.core.events().await;
    let a = fx.use_effect("builtin:vignette").await;
    assert_eq!(a["path"], "effects/vignette.html");
    assert_eq!(a["header"]["title"], "Vignette");
    ev.wait_for(|e| e["type"] == "effects").await;
    let file = dir.join("effects").join("vignette.html");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), VIGNETTE);
    let b = fx.use_effect("builtin:vignette").await;
    assert_eq!(
        b["path"], "effects/vignette.html",
        "the same bytes are reused"
    );
    let names: Vec<String> = std::fs::read_dir(dir.join("effects"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["vignette.html"]);

    std::fs::write(&file, page("Changed")).unwrap();
    let c = fx.use_effect("builtin:vignette").await;
    assert_eq!(c["path"], "effects/vignette-2.html");
    assert_eq!(
        std::fs::read_to_string(dir.join("effects").join("vignette-2.html")).unwrap(),
        VIGNETTE
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), page("Changed"));

    // A folder: every file, compared file by file.
    let g = fx.use_effect("builtin:grain").await;
    assert_eq!(g["path"], "effects/grain");
    assert_eq!(
        std::fs::read_to_string(dir.join("effects").join("grain").join("noise.js")).unwrap(),
        "// noise\n"
    );
    assert_eq!(
        fx.use_effect("builtin:grain").await["path"],
        "effects/grain"
    );
    std::fs::write(dir.join("effects").join("grain").join("extra.js"), "x").unwrap();
    assert_eq!(
        fx.use_effect("builtin:grain").await["path"],
        "effects/grain-2"
    );

    // A project path answers itself.
    let p = fx.use_effect("effects/vignette-2.html").await;
    assert_eq!(p["path"], "effects/vignette-2.html");
    assert_eq!(p["header"]["title"], "Vignette");

    let r = fx
        .core
        .post("/api/effects/use", json!({ "use": "builtin:broken" }))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.text().contains("first line"), "{}", r.text());
    let r = fx
        .core
        .post("/api/effects/use", json!({ "use": "builtin:nope" }))
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kept_effect_is_used_in_another_project_with_the_same_bytes() {
    let fx = Fx::boot().await;
    let _a = fx.project().await;
    let w = fx.write("글리치 효과", &page("Neon Glitch")).await;
    assert_eq!(w.status, 200, "{}", w.text());
    let mut ev = fx.core.events().await;
    let kept = fx.keep("effects/글리치 효과.html", agent()).await;
    assert_eq!(kept["id"], "neon-glitch", "agents may keep");
    assert_eq!(kept["use"], "kept:neon-glitch");
    assert_eq!(kept["title"], "Neon Glitch");
    ev.wait_for(|e| e["type"] == "effects").await;
    let record: Value = serde_json::from_slice(
        &std::fs::read(fx.effects_dir().join("neon-glitch").join("effect.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(record["id"], "neon-glitch");
    assert_eq!(record["single"], true);
    assert_eq!(record["from"], "effects/글리치 효과.html");
    assert!(record["keptAt"].as_i64().unwrap() > 0);
    assert_eq!(
        fx.keep("effects/글리치 효과.html", agent()).await["id"],
        "neon-glitch",
        "the same bytes kept again are the same kept effect"
    );

    let b = fx.project().await;
    let c = fx.catalog().await;
    assert_eq!(named(&c["kept"], "neon-glitch")["title"], "Neon Glitch");
    let u = fx.use_effect("kept:neon-glitch").await;
    assert_eq!(u["path"], "effects/neon-glitch.html");
    assert_eq!(
        std::fs::read_to_string(b.join("effects").join("neon-glitch.html")).unwrap(),
        page("Neon Glitch")
    );
    let s = fx
        .core
        .get("/api/effects/source?use=kept:neon-glitch")
        .await;
    assert_eq!(s.json()["source"], page("Neon Glitch"));

    // A folder effect is kept whole.
    std::fs::create_dir_all(b.join("effects").join("ripple")).unwrap();
    std::fs::write(
        b.join("effects").join("ripple").join("index.html"),
        page("Ripple"),
    )
    .unwrap();
    std::fs::write(b.join("effects").join("ripple").join("wave.js"), "// wave").unwrap();
    let r = fx.keep("effects/ripple", human()).await;
    assert_eq!(r["id"], "ripple");
    assert_eq!(
        std::fs::read_to_string(fx.effects_dir().join("ripple").join("page").join("wave.js"))
            .unwrap(),
        "// wave"
    );
    let r = fx
        .core
        .post("/api/effects/keep", json!({ "path": "effects/none.html" }))
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
}

fn enc(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

/// A Korean title keeps its letters in the kept effect's id (never a bare `effect`), and that id works everywhere:
/// the catalog, `use` (the copy is `effects/<id>.html`), the source, removal. An id kept before (ASCII) still
/// resolves.
#[tokio::test(flavor = "multi_thread")]
async fn a_korean_title_names_its_kept_effect() {
    let fx = Fx::boot().await;
    let _a = fx.project().await;
    assert_eq!(fx.write("glow ko", &page("네온 글로우")).await.status, 200);
    assert_eq!(fx.write("other ko", &page("글리치!")).await.status, 200);
    let k = fx.keep("effects/glow ko.html", agent()).await;
    assert_eq!(k["id"], "네온-글로우");
    assert_eq!(k["use"], "kept:네온-글로우");
    assert_eq!(
        fx.keep("effects/other ko.html", agent()).await["id"],
        "글리치"
    );
    // A kept effect from before, with an ASCII id, still resolves.
    let old = fx.effects_dir().join("effect");
    std::fs::create_dir_all(old.join("page")).unwrap();
    std::fs::write(old.join("page").join("index.html"), page("효과")).unwrap();
    std::fs::write(
        old.join("effect.json"),
        json!({"id": "effect", "title": "효과", "from": "effects/효과.html", "keptAt": 1, "single": true})
            .to_string(),
    )
    .unwrap();

    let b = fx.project().await;
    let c = fx.catalog().await;
    assert_eq!(named(&c["kept"], "네온-글로우")["title"], "네온 글로우");
    assert_eq!(named(&c["kept"], "effect")["title"], "효과");
    let u = fx.use_effect("kept:네온-글로우").await;
    assert_eq!(u["path"], "effects/네온-글로우.html");
    assert_eq!(
        std::fs::read_to_string(b.join("effects").join("네온-글로우.html")).unwrap(),
        page("네온 글로우")
    );
    assert_eq!(
        fx.use_effect("kept:effect").await["path"],
        "effects/effect.html"
    );
    let s = fx
        .core
        .get(&format!(
            "/api/effects/source?use={}",
            enc("kept:네온-글로우")
        ))
        .await;
    assert_eq!(s.status, 200, "{}", s.text());
    assert_eq!(s.json()["source"], page("네온 글로우"));
    let r = fx
        .core
        .api(
            "DELETE",
            &format!("/api/effects/kept/{}", enc("네온-글로우")),
            Some(json!({ "actor": human() })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(!fx.effects_dir().join("네온-글로우").exists());
}

/// The project card named `name` in the catalog now.
async fn project_card(fx: &Fx, name: &str) -> Value {
    named(&fx.catalog().await["project"], name).clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_copy_names_its_source_only_while_its_bytes_are_the_same() {
    let fx = Fx::boot().await;
    let dir = fx.project().await;
    fx.use_effect("builtin:vignette").await;
    fx.use_effect("builtin:grain").await;
    assert_eq!(
        project_card(&fx, "vignette").await["copyOf"],
        "builtin:vignette"
    );
    assert_eq!(project_card(&fx, "grain").await["copyOf"], "builtin:grain");
    // Edited in place, its header kept: no longer a copy.
    let file = dir.join("effects").join("vignette.html");
    std::fs::write(&file, format!("{VIGNETTE}<!-- edited -->\n")).unwrap();
    let v = project_card(&fx, "vignette").await;
    assert_eq!(v["title"], "Vignette", "the header is the same");
    assert!(v.get("copyOf").is_none(), "{v}");
    // A folder with one more file is not a copy either.
    std::fs::write(dir.join("effects").join("grain").join("extra.js"), "x").unwrap();
    assert!(project_card(&fx, "grain").await.get("copyOf").is_none());
    // An effect kept from the project is the kept one's copy while unchanged.
    let w = fx.write("물결", &page("Ripple")).await;
    assert_eq!(w.status, 200, "{}", w.text());
    assert!(project_card(&fx, "물결").await.get("copyOf").is_none());
    let k = fx.keep("effects/물결.html", human()).await;
    assert_eq!(
        project_card(&fx, "물결").await["copyOf"],
        format!("kept:{}", k["id"].as_str().unwrap())
    );
    // Built-in and kept cards are no copies.
    let c = fx.catalog().await;
    assert!(named(&c["builtin"], "vignette").get("copyOf").is_none());
}

/// OVS moved the Korean of its own effects out of their pages: a project with the page as it was before still has a copy
/// of the built-in one, and using that again makes no second one.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_with_other_translations_is_still_a_copy() {
    let fx = Fx::boot().await;
    let dir = fx.project().await;
    fx.use_effect("builtin:vignette").await;
    let file = dir.join("effects").join("vignette.html");
    let ko = VIGNETTE.find(",\"ko\"").unwrap()..VIGNETTE.find("} -->").unwrap();
    for words in [
        "",
        r#","i18n":{"ja":{"title":"ビネット","about":"","labels":{"amount":"量"}}}"#,
    ] {
        let mut page = VIGNETTE.to_string();
        page.replace_range(ko.clone(), words);
        std::fs::write(&file, &page).unwrap();
        let card = project_card(&fx, "vignette").await;
        assert_eq!(card["copyOf"], "builtin:vignette", "{words}");
        if !words.is_empty() {
            assert_eq!(card["i18n"]["ja"]["labels"]["amount"], "量");
        }
        assert_eq!(
            fx.use_effect("builtin:vignette").await["path"],
            "effects/vignette.html"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), page);
        // Another setting is another effect.
        std::fs::write(&file, page.replace("\"max\":1", "\"max\":2")).unwrap();
        assert!(
            project_card(&fx, "vignette").await.get("copyOf").is_none(),
            "{words}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_user_removes_a_kept_effect_and_its_id_is_never_given_again() {
    let fx = Fx::boot().await;
    let _p = fx.project().await;
    assert_eq!(fx.write("glow", &page("Glow")).await.status, 200);
    let k = fx.keep("effects/glow.html", agent()).await;
    assert_eq!(k["id"], "glow");
    let r = fx
        .core
        .api(
            "DELETE",
            "/api/effects/kept/glow",
            Some(json!({ "actor": agent() })),
        )
        .await;
    assert_eq!(r.status, 403, "{}", r.text());
    assert!(fx.effects_dir().join("glow").is_dir());
    let mut ev = fx.core.events().await;
    let r = fx
        .core
        .api(
            "DELETE",
            "/api/effects/kept/glow",
            Some(json!({ "actor": human() })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["removed"], "glow");
    ev.wait_for(|e| e["type"] == "effects").await;
    assert!(!fx.effects_dir().join("glow").exists());
    assert_eq!(fx.catalog().await["kept"], json!([]));
    let again = fx.keep("effects/glow.html", human()).await;
    assert_eq!(again["id"], "glow-2", "a removed id is never given again");
    let r = fx
        .core
        .api(
            "DELETE",
            "/api/effects/kept/glow",
            Some(json!({ "actor": human() })),
        )
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn write_puts_pages_under_effects_and_checks_the_header() {
    let fx = Fx::boot().await;
    let dir = fx.project().await;
    let mut ev = fx.core.events().await;
    let w = fx.write("번개", &page("Lightning")).await;
    assert_eq!(w.status, 200, "{}", w.text());
    let w = w.json();
    assert_eq!(
        w["path"], "effects/번개.html",
        "a bare name goes under effects/"
    );
    assert_eq!(w["header"]["title"], "Lightning");
    let version = w["version"].as_str().unwrap().to_string();
    ev.wait_for(|e| {
        e["type"] == "effect" && e["path"] == "effects/번개.html" && e["version"] == version
    })
    .await;
    ev.wait_for(|e| e["type"] == "effects").await;
    assert_eq!(
        std::fs::read_to_string(dir.join("effects").join("번개.html")).unwrap(),
        page("Lightning")
    );
    let f = fx.write("effects/ripple/index.html", &page("Ripple")).await;
    assert_eq!(f.status, 200, "{}", f.text());
    assert_eq!(
        f.json()["path"],
        "effects/ripple",
        "a folder's page is the folder's effect"
    );

    for bad in [
        "scenes/x.html",
        "../x.html",
        "effects/../x.html",
        "C:/x.html",
        "/effects/x.html",
        "effects/a/b/c.html",
        "effects/ripple/other.html",
        "effects/x./index.html",
    ] {
        let r = fx.write(bad, &page("X")).await;
        assert_eq!(r.status, 400, "{bad}: {}", r.text());
    }
    assert!(!dir.join("x.html").exists());
    let r = fx.write("effects/plain.html", "<p>no header</p>").await;
    assert_eq!(r.status, 400);
    assert!(r.text().contains("first line"), "{}", r.text());
    assert!(!dir.join("effects").join("plain.html").exists());
    let r = fx
        .write(
            "effects/big.html",
            &format!("{}{}", page("Big"), "x".repeat(2 << 20)),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_that_is_not_utf8_is_listed_with_an_error() {
    let fx = Fx::boot().await;
    let dir = fx.project().await;
    std::fs::create_dir_all(dir.join("effects")).unwrap();
    let mut bytes = page("Odd").into_bytes();
    bytes.extend_from_slice(&[0xff, 0xfe, 0x00]);
    std::fs::write(dir.join("effects").join("odd.html"), bytes).unwrap();
    let c = fx.catalog().await;
    let odd = named(&c["project"], "odd");
    assert!(odd["error"].as_str().unwrap().contains("UTF-8"), "{odd}");
    let r = fx
        .core
        .post("/api/effects/use", json!({ "use": "effects/odd.html" }))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_watcher_tells_when_an_effect_file_changes() {
    let fx = Fx::boot().await;
    let dir = fx.project().await;
    std::fs::create_dir_all(dir.join("effects")).unwrap();
    // Let the watcher's first look note the project.
    tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
    let mut ev = fx.core.events().await;
    std::fs::write(dir.join("effects").join("x.html"), page("X")).unwrap();
    let e = ev
        .wait_for(|e| e["type"] == "effect" && e["path"] == "effects/x.html")
        .await;
    assert!(!e["version"].as_str().unwrap().is_empty());
    std::fs::write(
        dir.join("effects").join("x.html"),
        page("X changed and longer"),
    )
    .unwrap();
    let e2 = ev
        .wait_for(|e| e["type"] == "effect" && e["path"] == "effects/x.html")
        .await;
    assert_ne!(e["version"], e2["version"]);
}

/// Makes `link` a link to folder `to`: a junction on Windows (no privilege needed), a symbolic link elsewhere.
fn link_dir(to: &std::path::Path, link: &std::path::Path) {
    #[cfg(windows)]
    {
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(to)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "mklink /J");
    }
    #[cfg(not(windows))]
    std::os::unix::fs::symlink(to, link).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn effects_are_never_written_through_a_link() {
    let fx = Fx::boot().await;
    let dir = fx.project().await;
    let outside = fx.core.tmp.path().join("바깥 폴더");
    std::fs::create_dir_all(&outside).unwrap();
    link_dir(&outside, &dir.join("effects"));
    let r = fx.write("glow", &page("Glow")).await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.text().contains("link"), "{}", r.text());
    let r = fx
        .core
        .post("/api/effects/use", json!({ "use": "builtin:vignette" }))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(
        std::fs::read_dir(&outside).unwrap().count(),
        0,
        "nothing went outside"
    );

    // A folder effect that is a link.
    let other = fx.project().await;
    std::fs::create_dir_all(other.join("effects")).unwrap();
    link_dir(&outside, &other.join("effects").join("ripple"));
    let r = fx.write("effects/ripple/index.html", &page("Ripple")).await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(
        std::fs::read_dir(&outside).unwrap().count(),
        0,
        "nothing went outside"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn windows_device_names_are_refused() {
    let fx = Fx::boot().await;
    let _dir = fx.project().await;
    for bad in [
        "nul",
        "effects/CON.html",
        "effects/aux/index.html",
        "com1.html",
    ] {
        let r = fx.write(bad, &page("X")).await;
        assert_eq!(r.status, 400, "{bad}: {}", r.text());
    }
}

/// The RGB of pixel (x, y) of a PNG.
fn png_pixel(png: &[u8], x: u32, y: u32) -> [u8; 3] {
    use std::io::Write;
    let mut child = std::process::Command::new(ovs_media::ffmpeg_path().expect("ffmpeg"))
        .args(["-v", "error", "-f", "png_pipe", "-i", "-"])
        .args([
            "-vf",
            &format!("crop=1:1:{x}:{y}"),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(png).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success() && out.stdout.len() == 3, "{out:?}");
    [out.stdout[0], out.stdout[1], out.stdout[2]]
}

/// A project in `효과 테스트` with a 320x180 grey picture: `fx` (frames 0..30) has the built-in vignette at 0.9,
/// `plain` (30..60) nothing. Its folder and main sequence.
async fn vignette_clips(fx: &Fx) -> (PathBuf, String) {
    let ffmpeg = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let dir = fx.project().await;
    let vignette = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../playbooks/effects/vignette.html"),
    )
    .unwrap();
    let w = fx.write("effects/비네트 vignette.html", &vignette).await;
    assert_eq!(w.status, 200, "{}", w.text());
    let picture = dir.join("회색 grey.png");
    let ok = std::process::Command::new(&ffmpeg)
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x909090:s=320x180",
        ])
        .args(["-frames:v", "1"])
        .arg(&picture)
        .status()
        .unwrap();
    assert!(ok.success());
    let imp = fx
        .core
        .post("/api/import", json!({ "paths": [picture] }))
        .await;
    assert_eq!(imp.status, 200, "{}", imp.text());
    let asset = imp.json()["assets"][0]["id"].as_str().unwrap().to_string();
    let p = fx.core.get("/api/project").await.json();
    let seq = p["project"]["mainSequence"].as_str().unwrap().to_string();
    let s = fx.core.get(&format!("/api/sequence/{seq}")).await.json();
    let v1 = s["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "video")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let item = |id: &str, start: i64, effects: Value| {
        json!({ "op": "addItem", "sequence": seq, "track": v1, "item": {
            "id": id, "type": "clip", "start": start, "asset": asset, "in": 0, "out": 30, "volumeDb": 0,
            "transform": transform(), "effects": effects
        }})
    };
    let page = json!([{ "id": "v1", "effect": "effects/비네트 vignette.html", "on": true, "settings": { "amount": 0.9 } }]);
    let r = fx
        .core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [item("fx", 0, page), item("plain", 30, json!([]))] }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    (dir, seq)
}

/// `GET /api/frame` places a clip's page effects (stage 3 Task 10): a grey picture with the vignette has dark corners,
/// the same picture without it does not; the middle is the same.
#[tokio::test(flavor = "multi_thread")]
async fn effects_frame_shows_the_effect() {
    let fx = Fx::boot().await;
    let (dir, seq) = vignette_clips(&fx).await;
    let frame = |at: i64| {
        let (core, seq) = (&fx.core, seq.clone());
        async move {
            let f = core
                .get(&format!("/api/frame?sequence={seq}&at={at}&width=320"))
                .await;
            assert_eq!(f.status, 200, "{}", f.text());
            f.body
        }
    };
    let (with, without) = (frame(10).await, frame(40).await);
    let (wc, nc) = (png_pixel(&with, 2, 2), png_pixel(&without, 2, 2));
    let (wm, nm) = (png_pixel(&with, 160, 90), png_pixel(&without, 160, 90));
    assert!(wc[0] as i32 + 30 < nc[0] as i32, "corner {wc:?} vs {nc:?}");
    assert!(
        (wm[0] as i32 - nm[0] as i32).abs() <= 3,
        "middle {wm:?} vs {nm:?}"
    );
    // The span is kept: asking again reads it from the effect cache.
    let spans = || {
        std::fs::read_dir(dir.join("cache").join("effects"))
            .unwrap()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .count()
    };
    assert_eq!(spans(), 1);
    assert_eq!(frame(10).await, with);
    assert_eq!(spans(), 1);
}

/// Leftovers of an effect span that never finished (a temp file, a work folder), older than the grace.
fn leftovers(dir: &std::path::Path) -> (PathBuf, PathBuf) {
    let fx = dir.join("cache").join("effects");
    std::fs::create_dir_all(fx.join(".pump-old")).unwrap();
    let part = fx.join("old.mkv.part-1");
    std::fs::write(&part, b"x").unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&part)
        .unwrap()
        .set_modified(old)
        .unwrap();
    age_dir(&fx.join(".pump-old"), old);
    (part, fx.join(".pump-old"))
}

/// Sets a folder's modification time (Windows opens a folder only with backup semantics, to write its attributes).
fn age_dir(dir: &std::path::Path, at: std::time::SystemTime) {
    let mut o = std::fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_WRITE_ATTRIBUTES, FILE_FLAG_BACKUP_SEMANTICS
        o.access_mode(0x100).custom_flags(0x0200_0000);
    }
    #[cfg(not(windows))]
    o.read(true);
    o.open(dir).unwrap().set_modified(at).unwrap();
    let got = std::fs::metadata(dir).unwrap().modified().unwrap();
    assert!(
        got <= at + std::time::Duration::from_secs(1),
        "{} not aged",
        dir.display()
    );
}

async fn until_gone(p: &std::path::Path) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while p.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "{} stayed",
            p.display()
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// The effect cache is pruned when a project opens and when a render ends (stage 2's rule for the speed caches);
/// the spans the render made stay.
#[tokio::test(flavor = "multi_thread")]
async fn the_effect_cache_is_pruned_on_open_and_after_a_render() {
    let fx = Fx::boot().await;
    let (dir, seq) = vignette_clips(&fx).await;
    let (part, work) = leftovers(&dir);
    let o = fx
        .core
        .post("/api/project/open", json!({ "dir": dir }))
        .await;
    assert_eq!(o.status, 200, "{}", o.text());
    until_gone(&part).await;
    until_gone(&work).await;

    let (part, work) = leftovers(&dir);
    let r = fx
        .core
        .post(
            "/api/render",
            json!({ "sequence": seq, "outFile": dir.join("out 출력.mp4"), "size": 360 }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let j = loop {
        let j = fx.core.get(&format!("/api/jobs/{id}")).await.json();
        if matches!(j["state"].as_str(), Some("done" | "failed" | "cancelled")) {
            break j;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "render did not end: {j}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    };
    assert_eq!(j["state"], "done", "{j}");
    until_gone(&part).await;
    until_gone(&work).await;
    let spans = std::fs::read_dir(dir.join("cache").join("effects"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .count();
    assert_eq!(spans, 1, "the render's span stays");
}

/// `GET /api/frame` of a reversed clip and of a ramp with the vignette in a fresh project (no render has made the
/// reversed intermediate): the corners are darker than the same frames without the effect, the middle the same.
#[tokio::test(flavor = "multi_thread")]
async fn effects_frame_of_a_reversed_and_a_ramped_clip() {
    let ffmpeg = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let fx = Fx::boot().await;
    let dir = fx.project().await;
    let vignette = std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../playbooks/effects/vignette.html"),
    )
    .unwrap();
    let w = fx.write("effects/비네트 vignette.html", &vignette).await;
    assert_eq!(w.status, 200, "{}", w.text());
    let video = dir.join("단계 levels.mp4");
    let ok = std::process::Command::new(&ffmpeg)
        .args(["-nostdin", "-y", "-loglevel", "error", "-f", "lavfi", "-i"])
        .arg("color=black:s=320x180:r=30,format=gray,geq=lum=40+N*3")
        .args([
            "-frames:v",
            "60",
            "-c:v",
            "mpeg4",
            "-q:v",
            "2",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&video)
        .status()
        .unwrap();
    assert!(ok.success());
    let imp = fx
        .core
        .post("/api/import", json!({ "paths": [video] }))
        .await;
    assert_eq!(imp.status, 200, "{}", imp.text());
    let asset = imp.json()["assets"][0]["id"].as_str().unwrap().to_string();
    let p = fx.core.get("/api/project").await.json();
    let seq = p["project"]["mainSequence"].as_str().unwrap().to_string();
    let s = fx.core.get(&format!("/api/sequence/{seq}")).await.json();
    let v1 = s["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["kind"] == "video")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let page = json!([{ "id": "v1", "effect": "effects/비네트 vignette.html", "on": true, "settings": { "amount": 0.9 } }]);
    // Backwards over source 0..30 at 0 and at 100 (no effect); a 1x→0.5x ramp over 0..30 at 200 and 300.
    let item = |id: &str, start: i64, ramp: bool, effects: Value| {
        let mut c = json!({ "id": id, "type": "clip", "start": start, "asset": asset, "in": 0, "out": 30,
            "volumeDb": 0, "transform": transform(), "effects": effects });
        if ramp {
            c["speed"] = json!({ "keys": [{ "f": 0, "v": 1 }, { "f": 30, "v": 0.5 }] });
            c["speedFrom"] = json!(0);
            c["duration"] = json!(45);
        } else {
            c["speed"] = json!(-1);
            c["speedFrom"] = json!(30);
            c["duration"] = json!(30);
        }
        json!({ "op": "addItem", "sequence": seq, "track": v1, "item": c })
    };
    let r = fx
        .core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [
                item("rev", 0, false, page.clone()), item("rev-plain", 100, false, json!([])),
                item("ramp", 200, true, page), item("ramp-plain", 300, true, json!([])),
            ] }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let frame = |at: i64| {
        let (core, seq) = (&fx.core, seq.clone());
        async move {
            let f = core
                .get(&format!("/api/frame?sequence={seq}&at={at}&width=320"))
                .await;
            assert_eq!(f.status, 200, "frame {at}: {}", f.text());
            f.body
        }
    };
    for (with, without) in [(10, 110), (220, 320)] {
        let (a, b) = (frame(with).await, frame(without).await);
        let (ac, bc) = (png_pixel(&a, 2, 2), png_pixel(&b, 2, 2));
        let (am, bm) = (png_pixel(&a, 160, 90), png_pixel(&b, 160, 90));
        assert!(
            ac[0] as i32 + 20 < bc[0] as i32,
            "frame {with}: corner {ac:?} vs {bc:?}"
        );
        assert!(
            (am[0] as i32 - bm[0] as i32).abs() <= 4,
            "frame {with}: middle {am:?} vs {bm:?}"
        );
    }
}
