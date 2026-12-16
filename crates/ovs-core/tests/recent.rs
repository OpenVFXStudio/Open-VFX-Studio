//! Recent projects (`GET /api/recent`): the studio's welcome screen lists them so a project is one click away.
use crate::common;

use common::*;
use serde_json::json;

#[tokio::test]
async fn opened_and_created_projects_are_listed_newest_first_once_each() {
    let core = Core::boot().await;
    assert_eq!(core.get("/api/recent").await.json()["projects"], json!([]));

    let a = core.tmp.path().join("Alpha");
    let b = core.tmp.path().join("Beta");
    assert_eq!(
        core.post("/api/project/create", json!({ "dir": a, "name": "Alpha" }))
            .await
            .status,
        200
    );
    assert_eq!(
        core.post("/api/project/create", json!({ "dir": b, "name": "Beta" }))
            .await
            .status,
        200
    );
    assert_eq!(
        core.post("/api/project/open", json!({ "dir": a }))
            .await
            .status,
        200
    );

    let list = core.get("/api/recent").await.json()["projects"].clone();
    let names: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Alpha", "Beta"]);
    assert_eq!(list[0]["dir"], json!(a.to_string_lossy()));
    assert_eq!(list[0]["exists"], json!(true));
}

#[tokio::test]
async fn a_moved_project_is_marked_missing_and_the_list_survives_a_restart() {
    let core = Core::boot().await;
    let a = core.tmp.path().join("Gone");
    core.post("/api/project/create", json!({ "dir": a, "name": "Gone" }))
        .await;
    let list = ovs_core::recent::load_recent(core.home.path());
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].name, "Gone");

    let b = core.tmp.path().join("Other");
    core.post("/api/project/create", json!({ "dir": b, "name": "Other" }))
        .await;
    std::fs::remove_dir_all(&a).ok();
    let list = core.get("/api/recent").await.json()["projects"].clone();
    assert_eq!(list[1]["name"], json!("Gone"));
    assert_eq!(list[1]["exists"], json!(false));
}

#[test]
fn keeps_at_most_ten() {
    let home = Tmp::new("ovs-recent-");
    for i in 0..12 {
        ovs_core::recent::remember(
            home.path(),
            std::path::Path::new(&format!("C:/p{i}")),
            &format!("P{i}"),
        );
    }
    let list = ovs_core::recent::load_recent(home.path());
    assert_eq!(list.len(), 10);
    assert_eq!(list[0].name, "P11");
}

/// The welcome screen shows each recent project's format: `fps`, `width`, `height` from its project.json (null when
/// the folder no longer holds a project).
#[tokio::test]
async fn recent_projects_carry_their_frame_rate_and_size() {
    let core = Core::boot().await;
    let v = core.tmp.path().join("세로 영상");
    core.post(
        "/api/project/create",
        json!({ "dir": v, "name": "Vertical", "fps": 60, "width": 1080, "height": 1920 }),
    )
    .await;
    let g = core.tmp.path().join("Gone");
    core.post("/api/project/create", json!({ "dir": g, "name": "Gone" }))
        .await;
    std::fs::remove_dir_all(&g).ok();
    let list = core.get("/api/recent").await.json()["projects"].clone();
    let vert = list
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Vertical")
        .unwrap();
    assert_eq!(
        (&vert["fps"], &vert["width"], &vert["height"]),
        (&json!(60), &json!(1080), &json!(1920)),
        "{vert}"
    );
    let gone = list
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Gone")
        .unwrap();
    assert_eq!(gone["fps"], serde_json::Value::Null, "{gone}");
}
