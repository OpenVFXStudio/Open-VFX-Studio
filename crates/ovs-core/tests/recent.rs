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

/// An entry of the list for a project file with this id and name.
fn project(id: &str, name: &str) -> ovs_project::Project {
    serde_json::from_value(json!({
        "schema": 1, "id": id, "name": name, "fps": 30, "width": 1920, "height": 1080, "sampleRate": 48000,
        "mainSequence": "main", "sequenceIds": ["main"], "assets": {}, "settings": { "loudnessLufs": -14 },
    }))
    .unwrap()
}

#[test]
fn keeps_at_most_a_hundred() {
    let home = Tmp::new("ovs-recent-");
    for i in 0..102 {
        ovs_core::recent::remember(
            home.path(),
            std::path::Path::new(&format!("C:/p{i}")),
            &project(&format!("p{i}"), &format!("P{i}")),
        );
    }
    let list = ovs_core::recent::load_recent(home.path());
    assert_eq!(list.len(), 100);
    assert_eq!(list[0].name, "P101");
}

/// The size and rate are in the list itself: a project whose drive is not there still shows its shape.
#[tokio::test]
async fn a_missing_project_keeps_its_shape_and_can_be_taken_off_the_list() {
    let core = Core::boot().await;
    let v = core.tmp.path().join("세로 영상");
    core.post(
        "/api/project/create",
        json!({ "dir": v, "name": "Vertical", "fps": 60, "width": 1080, "height": 1920 }),
    )
    .await;
    let b = core.tmp.path().join("Other");
    core.post("/api/project/create", json!({ "dir": b, "name": "Other" }))
        .await;
    std::fs::remove_dir_all(&v).unwrap();
    let list = core.get("/api/recent").await.json()["projects"].clone();
    assert_eq!(list[1]["exists"], json!(false));
    assert_eq!(
        (&list[1]["fps"], &list[1]["width"], &list[1]["height"]),
        (&json!(60), &json!(1080), &json!(1920))
    );

    // Taking one off the list never touches its files.
    let r = core.post("/api/recent/remove", json!({ "dir": b })).await;
    assert_eq!((r.status, r.json()["removed"].clone()), (200, json!(true)));
    assert!(b.join("project.json").is_file());
    let r = core.post("/api/recent/remove", json!({ "dir": b })).await;
    assert_eq!(r.json()["removed"], json!(false));
    let list = core.get("/api/recent").await.json()["projects"].clone();
    assert_eq!(list.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_moved_project_is_found_again_in_its_place_in_the_list() {
    let core = Core::boot().await;
    let (a, moved) = (core.tmp.path().join("A"), core.tmp.path().join("새 자리"));
    core.post("/api/project/create", json!({ "dir": a, "name": "A" }))
        .await;
    let b = core.tmp.path().join("B");
    core.post("/api/project/create", json!({ "dir": b, "name": "B" }))
        .await;
    std::fs::rename(&a, &moved).unwrap();

    // Another project's folder is refused, and one without a project.
    let r = core
        .post("/api/recent/find", json!({ "dir": a, "to": b }))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert!(r.text().contains("OtherProject"), "{}", r.text());
    let r = core
        .post(
            "/api/recent/find",
            json!({ "dir": a, "to": core.tmp.path() }),
        )
        .await;
    assert_eq!(r.status, 404, "{}", r.text());

    let r = core
        .post("/api/recent/find", json!({ "dir": a, "to": moved }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let list = core.get("/api/recent").await.json()["projects"].clone();
    assert_eq!(list[0]["name"], json!("B"));
    assert_eq!(list[1]["dir"], json!(moved.to_string_lossy()));
    assert_eq!(list[1]["exists"], json!(true));
}

/// A list written before 0.2.0 has no size: it comes from project.json, as before.
#[tokio::test]
async fn an_older_list_still_shows_the_size() {
    let core = Core::boot().await;
    let a = core.tmp.path().join("Old");
    core.post(
        "/api/project/create",
        json!({ "dir": a, "name": "Old", "fps": 25, "width": 1280, "height": 720 }),
    )
    .await;
    std::fs::write(
        core.home.path().join("recent.json"),
        json!([{ "dir": a, "name": "Old", "openedAt": "2026-12-01T00:00:00.000Z" }]).to_string(),
    )
    .unwrap();
    let p = core.get("/api/recent").await.json()["projects"][0].clone();
    assert_eq!((&p["width"], &p["fps"]), (&json!(1280), &json!(25)), "{p}");
}

/// The home screen never waits for a drive: what is not known in time is null, and comes later.
#[test]
fn a_slow_drive_never_holds_the_list_up() {
    use ovs_core::recent::{Presence, RecentProject, Seen};
    use std::time::{Duration, Instant};
    let (told, hears) = std::sync::mpsc::channel();
    let disk = |p: &RecentProject| {
        if p.dir.contains("slow") {
            std::thread::sleep(Duration::from_millis(900));
        }
        Seen {
            exists: true,
            ..Seen::default()
        }
    };
    let presence = Presence::new(disk, move || {
        let _ = told.send(());
    });
    // Two drives: each is looked at by itself.
    let (quick, slow) = if cfg!(windows) {
        ("C:/quick", "S:/slow")
    } else {
        ("/quick", "/slow")
    };
    let of = |dir: &str| RecentProject {
        dir: dir.into(),
        ..RecentProject::default()
    };
    let list = [of(quick), of(slow)];
    let t = Instant::now();
    let first = presence.look(&list, Duration::from_millis(200));
    assert!(t.elapsed() < Duration::from_millis(700));
    if cfg!(windows) {
        assert_eq!(first[0].as_ref().map(|s| s.exists), Some(true));
    }
    assert!(first[1].is_none());
    // It says when the answer is there.
    hears.recv_timeout(Duration::from_secs(5)).unwrap();
    let then = presence.look(&list, Duration::ZERO);
    assert_eq!(then[1].as_ref().map(|s| s.exists), Some(true));
}

/// The welcome screen shows each recent project's format, also of one whose folder is gone.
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
    core.post(
        "/api/project/create",
        json!({ "dir": g, "name": "Gone", "fps": 24 }),
    )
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
    assert_eq!(gone["fps"], json!(24), "{gone}");
}

/// A list from before 0.2.0 has no ids. Its projects get pictures all the same, and keep them when they are opened.
#[test]
fn an_older_entry_keeps_its_pictures_when_it_is_opened() {
    let home = Tmp::new("ovs-recent-");
    let list = |id: serde_json::Value| {
        let mut e = json!({"dir": "C:\\p", "name": "A", "openedAt": "2026-12-01T00:00:00Z",
            "pictures": {"key": "0123", "of": "x", "width": 16, "height": 9, "seconds": 1.0, "at": 0}});
        if !id.is_null() {
            e["id"] = id;
        }
        std::fs::write(home.path().join("recent.json"), json!([e]).to_string()).unwrap();
        ovs_core::recent::remember(
            home.path(),
            std::path::Path::new("C:\\p"),
            &project("one", "A"),
        );
        serde_json::from_str::<serde_json::Value>(
            &std::fs::read_to_string(home.path().join("recent.json")).unwrap(),
        )
        .unwrap()[0]["pictures"]["key"]
            .clone()
    };
    assert_eq!(list(json!(null)), "0123");
    assert_eq!(list(json!("one")), "0123");
    // Another project in that folder now.
    assert_eq!(list(json!("two")), json!(null));
}
