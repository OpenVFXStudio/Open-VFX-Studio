//! get_scene_example (motion graphics 2, goal 6): the agent reads OVS's tested example scenes (playbooks/scenes).
use crate::common;

use common::*;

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
