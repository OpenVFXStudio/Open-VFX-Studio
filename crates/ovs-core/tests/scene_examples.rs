//! get_scene_example (motion graphics 2, goal 6): the agent reads OVS's tested example scenes (playbooks/scenes).
use crate::common;

use common::*;
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn lists_the_examples_and_gives_one_with_all_its_files() {
    let core = Core::boot().await;
    let list = core.get("/api/scene-examples").await;
    assert_eq!(list.status, 200, "{}", list.text());
    let list = list.json();
    let all = list["examples"].as_array().unwrap();
    assert!(all.len() >= 18);
    let title = all.iter().find(|e| e["name"] == "title-card.html").unwrap();
    assert_eq!(title["kind"], "html");
    assert_eq!(title["title"], "Title card");
    assert!(title["about"].as_str().unwrap().len() > 20);
    assert!(
        title.get("files").is_none(),
        "the list is short: no sources"
    );
    let react = all.iter().find(|e| e["name"] == "title-card.tsx").unwrap();
    assert_eq!(react["kind"], "react");
    let folder = core.get("/api/scene-examples/news-ticker").await.json();
    assert_eq!(folder["kind"], "folder");
    let files = folder["files"].as_object().unwrap();
    let mut names: Vec<&str> = files.keys().map(String::as_str).collect();
    names.sort();
    assert_eq!(names, ["index.html", "main.js", "style.css"]);
    assert!(files["index.html"].as_str().unwrap().contains("style.css"));
    let one = core.get("/api/scene-examples/bar-chart.html").await.json();
    assert!(
        one["files"]["bar-chart.html"]
            .as_str()
            .unwrap()
            .contains("import * as d3 from 'd3'")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn only_examples_are_readable() {
    let core = Core::boot().await;
    for name in [
        "nope.html",
        "..%2F..%2FCargo.toml",
        "..",
        "news-ticker%2Fmain.js",
    ] {
        let r = core.get(&format!("/api/scene-examples/{name}")).await;
        assert_eq!(r.status, 404, "{name}: {}", r.text());
    }
}

/// The text library: the examples whose card names it, with the fields the studio shows as controls.
#[tokio::test(flavor = "multi_thread")]
async fn text_templates_say_their_fields() {
    let core = Core::boot().await;
    let list = core.get("/api/scene-examples").await.json();
    let all = list["examples"].as_array().unwrap();
    let hook = all.iter().find(|e| e["name"] == "text-hook.html").unwrap();
    assert_eq!(hook["library"], "text");
    assert_eq!(hook["fields"][0]["name"], "text");
    // Its words in other languages are the studio's (apps/studio/src/i18n/own.ts).
    assert!(hook.get("ko").is_none() && hook["fields"][0].get("ko").is_none());
    let chart = all.iter().find(|e| e["name"] == "bar-chart.html").unwrap();
    assert!(chart.get("library").is_none() && chart.get("fields").is_none());
}

/// Used in the project, an example is a file of the project: the same one again while it is as OVS made it, another
/// name once it was changed; never written over.
#[tokio::test(flavor = "multi_thread")]
async fn using_an_example_copies_it_once_and_never_over_a_changed_one() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let copy = || async {
        let r = core
            .post("/api/scene-examples/text-hook.html/use", json!({}))
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    };
    let first = copy().await;
    assert_eq!(first["src"], "scenes/text-hook.html");
    assert_eq!(first["props"]["color"], "#111317");
    assert_eq!(copy().await["src"], "scenes/text-hook.html");
    let file = dir.join("scenes/text-hook.html");
    std::fs::write(&file, "mine").unwrap();
    assert_eq!(copy().await["src"], "scenes/text-hook-2.html");
    assert_eq!(copy().await["src"], "scenes/text-hook-2.html");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine");
    let folder = core
        .post("/api/scene-examples/news-ticker/use", json!({}))
        .await;
    assert_eq!(folder.json()["src"], "scenes/news-ticker");
    assert!(dir.join("scenes/news-ticker/main.js").is_file());
    let none = core
        .post("/api/scene-examples/nope.html/use", json!({}))
        .await;
    assert_eq!(none.status, 404);
}

/// The text library's tiles play the example itself, before anything is copied into the project.
#[tokio::test(flavor = "multi_thread")]
async fn an_example_plays_as_a_scene_page_without_being_copied() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let mt = core.media_token.clone();
    let page = |rest: &str| format!("/media/__ovs__/{mt}/{rest}?scene=1&duration=90");
    let r = core.get(&page("__examples__/text-hook.html")).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(
        opened_page(&r.text()).contains("window.__ovs.seek"),
        "a scene page"
    );
    assert!(!dir.join("scenes/text-hook.html").exists());
    for bad in ["__examples__/nope.html", "__examples__/..%2FAGENTS.md"] {
        let r = core.get(&page(bad)).await;
        assert!(matches!(r.status, 403 | 404), "{bad}: {}", r.status);
    }
}
