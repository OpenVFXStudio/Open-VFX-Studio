//! A project in one step: with a name and folder of its own (`GET /api/project/suggest`, a create without `dir`), and
//! made of the files a person drops on the home screen (`files`).
use crate::common;

use std::path::{Path, PathBuf};

use common::*;
use serde_json::{Value, json};

fn ff(args: &[&str], out: &Path) {
    let ok = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-nostdin", "-y", "-loglevel", "error"])
        .args(args)
        .arg(out)
        .status()
        .unwrap();
    assert!(ok.success());
}

fn film(out: &Path, size: &str, rate: &str, secs: &str) {
    let src = format!("testsrc2=s={size}:r={rate}:d={secs}");
    let args = [
        "-f", "lavfi", "-i", &src, "-c:v", "mpeg4", "-pix_fmt", "yuv420p",
    ];
    ff(&args, out);
}

/// A core whose list has one project, in `<tmp>/영상 작업`: new ones go beside it, never into the real Videos folder.
async fn core() -> (Core, PathBuf) {
    let core = Core::boot().await;
    let home = core.tmp.path().join("영상 작업");
    let r = core
        .post(
            "/api/project/create",
            json!({ "dir": home.join("First"), "name": "First" }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    (core, home)
}

async fn clips(core: &Core, project: &Value) -> Vec<(String, String, i64, i64)> {
    let id = project["mainSequence"].as_str().unwrap();
    let s = core.get(&format!("/api/sequence/{id}")).await.json();
    let mut all = vec![];
    for t in s["tracks"].as_array().unwrap() {
        for i in t["items"].as_array().unwrap() {
            let path = project["assets"][i["asset"].as_str().unwrap()]["path"]
                .as_str()
                .unwrap();
            all.push((
                t["kind"].as_str().unwrap().to_string(),
                Path::new(path)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                i["start"].as_i64().unwrap(),
                i["out"].as_i64().unwrap() - i["in"].as_i64().unwrap(),
            ));
        }
    }
    all
}

#[tokio::test]
async fn a_new_project_gets_a_free_name_beside_the_others() {
    let (core, home) = core().await;
    let ask = "/api/project/suggest?name=%EC%83%88%20%EC%98%81%EC%83%81"; // 새 영상
    let s = core.get(ask).await.json();
    assert_eq!(s["name"], "새 영상");
    assert_eq!(s["parent"], json!(home.to_string_lossy()));
    assert_eq!(s["dir"], json!(home.join("새 영상").to_string_lossy()));
    assert!(!home.join("새 영상").exists(), "asking makes nothing");

    // Without `dir` it is made there, and the next one finds that name taken.
    let one = json!({ "name": "새 영상", "fps": 30, "width": 1080, "height": 1920 });
    let r = core.post("/api/project/create", one.clone()).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["dir"], s["dir"]);
    assert_eq!(r.json()["project"]["height"], 1920);
    let r = core.post("/api/project/create", one).await.json();
    assert_eq!(r["project"]["name"], "새 영상 2");
    assert_eq!(r["dir"], json!(home.join("새 영상 2").to_string_lossy()));

    // A folder of that name that holds something else is taken too.
    std::fs::create_dir_all(home.join("Trip")).unwrap();
    let s = core.get("/api/project/suggest?name=Trip").await.json();
    assert_eq!(s["name"], "Trip 2");
    // What a folder's name cannot hold stays in the project's.
    let s = core
        .get("/api/project/suggest?name=Day%201%3A%20sea.")
        .await
        .json();
    assert_eq!(s["name"], "Day 1: sea.");
    assert_eq!(s["dir"], json!(home.join("Day 1- sea").to_string_lossy()));
}

#[tokio::test]
async fn without_a_folder_or_files_the_name_is_asked_for() {
    let (core, _) = core().await;
    let r = core.post("/api/project/create", json!({})).await;
    assert_eq!(r.status, 400, "{}", r.text());
}

#[tokio::test]
async fn files_make_a_project_in_the_first_ones_shape_and_rate() {
    let (core, home) = core().await;
    let at = core.tmp.path().join("카메라");
    std::fs::create_dir_all(&at).unwrap();
    let side = at.join("side.mp4");
    film(&side, "320x180", "25", "1");
    // A phone held upright stores its picture on its side.
    let phone = at.join("해변 1.mp4");
    let args = [
        "-display_rotation",
        "90",
        "-i",
        side.to_str().unwrap(),
        "-c",
        "copy",
    ];
    ff(&args, &phone);
    let wide = at.join("wide.mp4");
    film(&wide, "640x360", "50", "2");
    let photo = at.join("photo.png");
    ff(
        &["-f", "lavfi", "-i", "color=s=64x64:d=1", "-frames:v", "1"],
        &photo,
    );
    let song = at.join("song.wav");
    ff(&["-f", "lavfi", "-i", "sine=d=3"], &song);
    let notes = at.join("notes.txt");
    std::fs::write(&notes, "not a video").unwrap();
    let gone = at.join("gone.mp4");

    // The sound first and a file twice: the shape is the first video's all the same.
    let files = [&song, &phone, &notes, &wide, &gone, &at, &photo, &phone];
    let r = core
        .post("/api/project/create", json!({ "files": files }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = r.json();
    let p = &r["project"];
    assert_eq!(p["name"], "해변 1");
    assert_eq!(r["dir"], json!(home.join("해변 1").to_string_lossy()));
    assert_eq!(
        (&p["width"], &p["height"], &p["fps"]),
        (&json!(180), &json!(320), &json!(25))
    );
    assert_eq!(p["assets"].as_object().unwrap().len(), 4);
    let row = |k: &str, n: &str, s: i64, l: i64| (k.to_string(), n.to_string(), s, l);
    let mut got = clips(&core, p).await;
    got.sort();
    assert_eq!(
        got,
        [
            row("audio", "song.wav", 0, 75),
            row("video", "photo.png", 75, 125),
            row("video", "wide.mp4", 25, 50),
            row("video", "해변 1.mp4", 0, 25),
        ]
    );
    let left: Vec<(String, &str)> = r["refused"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["path"].as_str().unwrap().to_string(),
                x["why"].as_str().unwrap(),
            )
        })
        .collect();
    let s = |p: &Path| p.to_string_lossy().into_owned();
    assert_eq!(
        left,
        [
            (s(&notes), "unreadable"),
            (s(&gone), "missing"),
            (s(&at), "folder")
        ]
    );

    // All of it is one step.
    let h = core.get("/api/history?summary=1").await.json();
    let last = h["entries"].as_array().unwrap().last().unwrap()["id"].clone();
    let u = core.post("/api/undo", json!({ "entryId": last })).await;
    assert_eq!(u.status, 200, "{}", u.text());
    let p = core.get("/api/project").await.json()["project"].clone();
    assert_eq!(p["assets"], json!({}));
    assert!(clips(&core, &p).await.is_empty());
}

#[tokio::test]
async fn nothing_is_made_when_no_file_can_be_used() {
    let (core, home) = core().await;
    let notes = core.tmp.path().join("notes.txt");
    std::fs::write(&notes, "x").unwrap();
    let r = core
        .post("/api/project/create", json!({ "files": [notes] }))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let e = r.json()["error"].clone();
    assert_eq!(e["code"], "NoUsableFiles");
    assert_eq!(e["refused"][0]["why"], "unreadable");
    assert!(!home.join("notes").exists());
    // The project that was open still is.
    let open = core.get("/api/project").await.json();
    assert_eq!(open["project"]["name"], "First");
}

#[tokio::test]
async fn sounds_and_pictures_alone_make_a_project_too_and_what_is_asked_for_wins() {
    let (core, home) = core().await;
    let song = core.tmp.path().join("노래.wav");
    ff(&["-f", "lavfi", "-i", "sine=d=1"], &song);
    let r = core
        .post("/api/project/create", json!({ "files": [song] }))
        .await
        .json();
    let p = &r["project"];
    assert_eq!((&p["name"], &p["width"]), (&json!("노래"), &json!(1920)));
    // A tall photo: a tall video, not one of the photo's millions of pixels.
    let photo = core.tmp.path().join("tall.png");
    ff(
        &["-f", "lavfi", "-i", "color=s=600x900:d=1", "-frames:v", "1"],
        &photo,
    );
    let r = core
        .post("/api/project/create", json!({ "files": [photo] }))
        .await
        .json();
    let p = &r["project"];
    assert_eq!(
        (&p["width"], &p["height"]),
        (&json!(1080), &json!(1920)),
        "{r}"
    );

    let dir = home.join("Mine");
    let body = json!({ "files": [photo], "dir": dir, "name": "My film", "fps": 24, "width": 1080, "height": 1080 });
    let r = core.post("/api/project/create", body).await.json();
    let p = &r["project"];
    assert_eq!(r["dir"], json!(dir.to_string_lossy()));
    assert_eq!(
        (&p["name"], &p["fps"], &p["height"]),
        (&json!("My film"), &json!(24), &json!(1080))
    );
}
