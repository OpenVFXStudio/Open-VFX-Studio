//! File > Save a copy: `POST /api/project/copy`.
use crate::common::{Core, Tmp, clip_op, human};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// What models made of a clip's sound and pictures, without which the copy could not be exported, and the words they
/// heard in its file.
const MADE: [&str; 3] = [
    "media/clean/k/m/0.wav",
    "media/smooth/k/m/0_30.mkv",
    "media/words/made.json",
];

fn write(file: &Path, text: &str) {
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

fn read(file: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
}

fn asset(id: &str, path: &str) -> Value {
    json!({ "op": "addAsset", "asset": { "id": id, "path": path, "kind": "video", "durationFrames": 300, "srcFps": 30, "width": 1920, "height": 1080, "hasAudio": false, "vfr": false, "proxy": null, "meta": {} } })
}

/// The open project with a clip made in its folder, one from elsewhere and a scene, all as edits not saved yet.
async fn filled(core: &Core, tmp: &Tmp) -> (PathBuf, PathBuf) {
    let (dir, seq, v1) = core.with_project().await;
    let outside = tmp.path().join("내 영상").join("shot one.mp4");
    write(&outside, "outside");
    write(&dir.join("generated/j1/made.mp4"), "made");
    write(&dir.join("cache/proxies/made.mp4"), "small");
    write(&dir.join("cache/thumbs/made.jpg"), "strip");
    write(&dir.join("cache/thumbs/made-1.jpg"), "more");
    write(&dir.join("cache/thumbs/made.json"), "{}");
    write(&dir.join("cache/thumbs/madeup.jpg"), "of another");
    write(&dir.join("scenes/title.html"), "<p>one</p>");
    let mut made = asset("made", "generated/j1/made.mp4");
    made["asset"]["proxy"] = json!("cache/proxies/made.mp4");
    made["asset"]["meta"] = json!({ "thumbs": "cache/thumbs/made.jpg" });
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [asset("out", &outside.to_string_lossy()), made, clip_op(&seq, &v1, "c1", 0, 30)] }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    for made in MADE {
        std::fs::create_dir_all(dir.join(made).parent().unwrap()).unwrap();
        std::fs::write(dir.join(made), made).unwrap();
    }
    (dir, outside)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_is_a_project_of_its_own_and_doubles_no_media() {
    let core = Core::boot().await;
    let tmp = Tmp::new("ovs-copy");
    let (dir, outside) = filled(&core, &tmp).await;
    let to = tmp.path().join("Film copy");
    let r = core
        .post(
            "/api/project/copy",
            json!({ "to": to, "name": " Film copy ", "actor": human() }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json(), json!({ "dir": to, "name": "Film copy" }));

    // The open one stays open; the copy has the edit that was not saved yet.
    let open = core.get("/api/project").await.json();
    assert_eq!(open["dir"], json!(dir));
    let made = read(&to.join("project.json"));
    assert_eq!(made["name"], "Film copy");
    assert_ne!(made["id"], open["project"]["id"]);
    assert_eq!(made["assets"]["out"]["path"], json!(outside));
    assert_eq!(made["assets"]["made"]["path"], "generated/j1/made.mp4");
    assert!(!to.join("assets/shot one.mp4").exists());
    assert_eq!(
        std::fs::read_to_string(to.join("cache/proxies/made.mp4")).unwrap(),
        "small"
    );
    // Of the strips of small pictures the project names only the first: the others and their list belong to it.
    for (file, there) in [
        ("made.jpg", true),
        ("made-1.jpg", true),
        ("made.json", true),
        ("madeup.jpg", false),
    ] {
        let it = to.join("cache/thumbs").join(file);
        assert_eq!(it.exists(), there, "{file}");
    }
    for made in MADE {
        assert_eq!(
            std::fs::read_to_string(to.join(made)).unwrap(),
            made,
            "{made}"
        );
    }
    let recent = core.get("/api/recent").await.json();
    assert_eq!(recent["projects"][0]["dir"], json!(to));

    // Each has its scenes, and neither needs the other's folder.
    std::fs::write(dir.join("scenes/title.html"), "<p>two</p>").unwrap();
    assert_eq!(
        std::fs::read_to_string(to.join("scenes/title.html")).unwrap(),
        "<p>one</p>"
    );
    core.open(&to).await;
    let items = core.get("/api/timelines").await.json();
    assert_eq!(items["timelines"][0]["clips"], 1);
    let history = core.get("/api/history?summary=1").await.json();
    assert_eq!(history["entries"], json!([]));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        std::fs::read_to_string(to.join("generated/j1/made.mp4")).unwrap(),
        "made"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn with_its_media_everything_lies_in_the_folder() {
    let core = Core::boot().await;
    let tmp = Tmp::new("ovs-copy");
    let (_, outside) = filled(&core, &tmp).await;
    // Another file of the same name, from another folder.
    let other = tmp.path().join("b/shot one.mp4");
    write(&other, "other");
    let more = json!({ "actor": human(), "ops": [asset("other", &other.to_string_lossy())] });
    assert_eq!(core.post("/api/ops", more).await.status, 200);
    let to = tmp.path().join("all");
    let r = core
        .post("/api/project/copy", json!({ "to": to, "media": true }))
        .await;
    assert_eq!(r.json()["name"], "all", "{}", r.text());
    let made = read(&to.join("project.json"));
    assert_eq!(made["assets"]["out"]["path"], "assets/shot one.mp4");
    assert_eq!(made["assets"]["other"]["path"], "assets/shot one-2.mp4");
    std::fs::write(&outside, "changed").unwrap();
    assert_eq!(
        std::fs::read_to_string(to.join("assets/shot one.mp4")).unwrap(),
        "outside"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_is_not_open_and_what_is_refused() {
    let core = Core::boot().await;
    let tmp = Tmp::new("ovs-copy");
    let (dir, _) = filled(&core, &tmp).await;
    let (other, _, _) = core.with_project().await;
    assert_ne!(other, dir);
    let to = tmp.path().join("again");
    let ask = |to: &Path| json!({ "dir": dir, "to": to, "name": "Again" });
    let r = core.post("/api/project/copy", ask(&to)).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        read(&to.join("project.json"))["assets"]
            .as_object()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(core.get("/api/project").await.json()["dir"], json!(other));

    let r = core.post("/api/project/copy", ask(&to)).await;
    assert_eq!(
        (r.status, r.json()["error"]["code"].clone()),
        (409, json!("NotEmpty"))
    );
    assert_eq!(read(&to.join("project.json"))["name"], "Again");
    for (body, status) in [
        (ask(&dir.join("inside")), 400),
        (ask(Path::new("somewhere")), 400),
        (
            json!({ "dir": tmp.path().join("none"), "to": tmp.path().join("x") }),
            404,
        ),
        (json!({ "dir": dir }), 400),
    ] {
        let r = core.post("/api/project/copy", body.clone()).await;
        assert_eq!(r.status, status, "{body}: {}", r.text());
    }
    assert!(!tmp.path().join("x").exists());
}
