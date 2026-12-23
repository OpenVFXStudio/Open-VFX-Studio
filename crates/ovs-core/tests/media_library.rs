//! The media library's upkeep over HTTP: used and missing files, taking unused ones out, and finding moved ones.
use crate::common::{Core, agent, fixtures, human, transform};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// A project, a folder `촬영` beside it with a video and a sound imported from it; `(project, folder, video, sound)`.
async fn shoot(core: &Core) -> (PathBuf, PathBuf, String, String) {
    ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let (dir, _, _) = core.with_project().await;
    let folder = dir.parent().unwrap().join("촬영 1");
    std::fs::create_dir_all(folder.join("소리")).unwrap();
    let (v, a) = (folder.join("bars.mp4"), folder.join("소리/tone.wav"));
    std::fs::copy(fixtures().join("bars-5s.mp4"), &v).unwrap();
    std::fs::copy(fixtures().join("tone-3s.wav"), &a).unwrap();
    let r = core
        .post("/api/import", json!({ "paths": [v, a], "actor": human() }))
        .await
        .json();
    let id = |i: usize| r["assets"][i]["id"].as_str().unwrap().to_string();
    (dir, folder, id(0), id(1))
}

async fn project(core: &Core) -> Value {
    core.get("/api/project").await.json()["project"].clone()
}

async fn place(core: &Core, asset: &str, out: i64) {
    let p = project(core).await;
    let seq = p["mainSequence"].as_str().unwrap();
    let s = core.get(&format!("/api/sequence/{seq}")).await.json();
    let v1 = s["tracks"][0]["id"].clone();
    let op = json!({ "op": "addItem", "sequence": seq, "track": v1, "item": { "id": "c1", "type": "clip", "start": 0,
        "asset": asset, "in": 0, "out": out, "volumeDb": 0, "transform": transform() } });
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": [op] }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

/// Takes back the last thing a person or an agent did.
async fn undo_last(core: &Core) {
    let h = core.get("/api/history?summary=1").await.json();
    let mine = |e: &&Value| e["actor"]["name"] != "ovs-core";
    let e = h["entries"].as_array().unwrap().iter().rfind(mine).unwrap();
    let r = core
        .post("/api/undo", json!({ "entryId": e["id"], "actor": human() }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["conflicts"], json!([]), "{}", r.text());
}

async fn check(core: &Core) -> Value {
    let r = core.post("/api/media/check", json!({})).await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_is_used_by_a_clip_a_scene_or_what_was_made_of_it() {
    let core = Core::boot().await;
    let (dir, _, v, a) = shoot(&core).await;
    // (`with_project` puts in one more, `av`, whose file was never there.)
    assert_eq!(check(&core).await, json!({ "used": {}, "missing": ["av"] }));
    place(&core, &v, 30).await;
    assert_eq!(check(&core).await["used"], json!({ v.as_str(): 1 }));
    // A scene that names the sound.
    std::fs::create_dir_all(dir.join("scenes/node_modules/x")).unwrap();
    std::fs::write(dir.join("scenes/node_modules/x/a.js"), "tone.wav").unwrap();
    assert!(
        check(&core).await["used"].get(&a).is_none(),
        "a package is not a scene"
    );
    std::fs::write(dir.join("scenes/t.html"), "<audio src='../media/tone.wav'>").unwrap();
    assert_eq!(check(&core).await["used"][&a], 1);
    // A used picture made from another one.
    std::fs::remove_file(dir.join("scenes/t.html")).unwrap();
    let op = json!({ "op": "setAsset", "asset": v, "patch": { "meta": { "recipe": { "inputs": { "image": "av" } } } } });
    core.post("/api/ops", json!({ "actor": human(), "ops": [op] }))
        .await;
    assert_eq!(
        check(&core).await["used"],
        json!({ v.as_str(): 1, "av": 1 })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn unused_files_leave_the_project_in_one_step_and_stay_on_the_disk() {
    let core = Core::boot().await;
    let (_, folder, v, a) = shoot(&core).await;
    place(&core, &v, 30).await;
    let mask = json!({ "op": "addAsset", "asset": { "id": "m1", "path": "generated/m1/mask.mkv", "kind": "video", "durationFrames": 90,
        "srcFps": 30, "width": 640, "height": 360, "hasAudio": false, "vfr": false, "proxy": null, "meta": {}, "role": "mask", "of": "av" } });
    core.post("/api/ops", json!({ "actor": human(), "ops": [mask] }))
        .await;
    // One in use: nothing goes.
    let r = core
        .post(
            "/api/media/remove",
            json!({ "assets": [a, v], "actor": human() }),
        )
        .await;
    assert_eq!(r.status, 409);
    assert!(
        r.text().contains("InUse")
            && r.text().contains("bars.mp4")
            && !r.text().contains("tone.wav"),
        "{}",
        r.text()
    );
    assert_eq!(project(&core).await["assets"].as_object().unwrap().len(), 4);
    // The mask of a removed file goes along.
    let r = core
        .post(
            "/api/media/remove",
            json!({ "assets": [a, "av", a], "actor": human() }),
        )
        .await;
    assert_eq!(r.json(), json!({ "removed": [a, "av"] }), "{}", r.text());
    assert_eq!(project(&core).await["assets"].as_object().unwrap().len(), 1);
    assert!(folder.join("소리/tone.wav").is_file());
    undo_last(&core).await;
    assert_eq!(project(&core).await["assets"].as_object().unwrap().len(), 4);
    assert_eq!(
        core.post("/api/media/remove", json!({ "assets": ["nope"] }))
            .await
            .status,
        404
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moved_file_is_found_with_the_others_and_undo_puts_it_back() {
    let core = Core::boot().await;
    let (_, folder, v, a) = shoot(&core).await;
    place(&core, &v, 30).await;
    let to = folder.with_file_name("촬영 2");
    // The previews of the files are being made: Windows lets the folder go once they are read.
    for _ in 0..200 {
        if std::fs::rename(&folder, &to).is_ok() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(to.is_dir());
    assert_eq!(check(&core).await["missing"].as_array().unwrap().len(), 3);
    assert_eq!(project(&core).await["assets"][&v]["missing"], true);

    // First only what would happen.
    let body = json!({ "asset": v, "path": to.join("bars.mp4"), "actor": human() });
    let r = core.post("/api/media/relink", body.clone()).await.json();
    assert_eq!(r["found"]["differs"], json!([]), "{r}");
    assert_eq!(r["others"][0]["asset"], a.as_str());
    assert!(
        r["others"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with("tone.wav")
    );
    assert_eq!(project(&core).await["assets"][&v]["missing"], true);

    let mut yes = body.clone();
    yes["apply"] = json!(true);
    let r = core.post("/api/media/relink", yes).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let p = project(&core).await;
    assert_eq!(p["assets"][&v]["missing"], false);
    assert!(Path::new(p["assets"][&a]["path"].as_str().unwrap()).is_file());
    assert_eq!(check(&core).await["missing"], json!(["av"]));
    // One step for all of it.
    undo_last(&core).await;
    let p = project(&core).await;
    assert!(
        p["assets"][&v]["path"].as_str().unwrap().contains("촬영 1"),
        "{p}"
    );
    assert!(p["assets"][&a]["path"].as_str().unwrap().contains("촬영 1"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_different_file_is_said_to_be_different() {
    let core = Core::boot().await;
    let (_, folder, v, _) = shoot(&core).await;
    place(&core, &v, 140).await;
    let other = folder.join("other.mp4");
    std::fs::copy(fixtures().join("vfr-4s.mp4"), &other).unwrap();
    let r = core
        .post(
            "/api/media/relink",
            json!({ "asset": v, "path": other, "apply": true, "others": false }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = r.json();
    let d = r["found"]["differs"].as_array().unwrap();
    let codes: Vec<&str> = d.iter().map(|x| x["code"].as_str().unwrap()).collect();
    assert_eq!(&codes[..2], ["length", "short"], "{r}");
    assert_eq!(d[1]["clips"], 1);
    // What was made of the old one is made again.
    assert_eq!(
        project(&core).await["assets"][&v]["meta"].get("proxyHeight"),
        None
    );
    // A sound is no video, and a file that is not there is none.
    let wav = folder.join("소리/tone.wav");
    let r = core
        .post("/api/media/relink", json!({ "asset": v, "path": wav }))
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert!(r.text().contains("OtherKind"));
    let r = core
        .post(
            "/api/media/relink",
            json!({ "asset": v, "path": "none.mp4" }),
        )
        .await;
    assert_eq!(r.status, 400);
}

#[tokio::test]
async fn folders_are_saved_with_the_project_and_an_old_one_has_none() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let file = || std::fs::read_to_string(dir.join("project.json")).unwrap();
    assert!(!file().contains("\"bins\""));
    let op = json!({ "op": "editBins", "bins": [{ "id": "b1", "name": "인터뷰" }], "put": [{ "asset": "av", "bin": "b1" }] });
    let r = core
        .post("/api/ops", json!({ "actor": agent(), "ops": [op] }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        project(&core).await["bins"],
        json!([{ "id": "b1", "name": "인터뷰", "assets": ["av"] }])
    );
    undo_last(&core).await;
    assert!(project(&core).await.get("bins").is_none());
}

/// The asset once everything is made of its file.
async fn made(core: &Core, id: &str) -> Value {
    for _ in 0..600 {
        let a = project(core).await["assets"][id].clone();
        let m = &a["meta"];
        if a["proxy"].is_string() && m["thumbs"].is_string() && m["waveform"].is_string() {
            return a;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("nothing was made of {id}");
}

fn files_of(a: &Value) -> [String; 3] {
    [&a["proxy"], &a["meta"]["thumbs"], &a["meta"]["waveform"]]
        .map(|v| v.as_str().unwrap().to_string())
}

/// `src` in other colours: the same length, size and sound.
fn regraded(src: &Path, to: &Path) {
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    let ok = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-y", "-v", "error", "-i"])
        .arg(src)
        .args(["-vf", "negate", "-c:v", "mpeg4", "-c:a", "copy"])
        .arg(to)
        .status()
        .unwrap();
    assert!(ok.success());
}

async fn relink(core: &Core, asset: &str, path: &Path) -> Value {
    let body =
        json!({ "asset": asset, "path": path, "apply": true, "others": false, "actor": human() });
    let r = core.post("/api/media/relink", body).await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_in_the_place_of_another_is_made_anew_a_moved_one_is_not() {
    let core = Core::boot().await;
    let (dir, folder, v, _) = shoot(&core).await;
    let first = made(&core, &v).await;
    let old: Vec<Vec<u8>> = files_of(&first)
        .iter()
        .map(|f| std::fs::read(dir.join(f)).unwrap())
        .collect();

    // Another file of the same length and size: nothing differs, and all is made of it.
    let graded = folder.join("bars graded.mp4");
    regraded(&folder.join("bars.mp4"), &graded);
    let r = relink(&core, &v, &graded).await;
    assert_eq!(r["found"]["differs"], json!([]), "{r}");
    let second = made(&core, &v).await;
    for (was, is) in files_of(&first).iter().zip(files_of(&second)) {
        assert_ne!(*was, is);
        assert!(dir.join(is).is_file());
    }
    // Undone, the first file shows what was made of it.
    undo_last(&core).await;
    for _ in 0..3 {
        // (What was made of the second one came in as edits of the core's own; they do not stay with the first.)
        tokio::task::yield_now().await;
    }
    let back = project(&core).await["assets"][&v].clone();
    assert_eq!(files_of(&back), files_of(&first), "{back}");
    for (f, was) in files_of(&back).iter().zip(&old) {
        assert_eq!(std::fs::read(dir.join(f)).unwrap(), *was, "{f}");
    }

    // The same file in another folder keeps them; a later one of its name does not.
    let to = folder.join("백업/bars.mp4");
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::rename(folder.join("bars.mp4"), &to).unwrap();
    relink(&core, &v, &to).await;
    let moved = project(&core).await["assets"][&v].clone();
    assert_eq!(files_of(&moved), files_of(&first));
    let later = folder.join("새 버전/bars.mp4");
    regraded(&to, &later);
    std::fs::remove_file(&to).unwrap();
    relink(&core, &v, &later).await;
    let third = made(&core, &v).await;
    assert_ne!(files_of(&third), files_of(&first));
}

/// The undo of an older relink would take the newer one back with it: it asks first, as with a clip.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_relink_is_not_undone_over_a_newer_one() {
    let core = Core::boot().await;
    let (_, folder, v, _) = shoot(&core).await;
    let (one, two) = (folder.join("one.mp4"), folder.join("two.mp4"));
    regraded(&folder.join("bars.mp4"), &one);
    regraded(&one, &two);
    relink(&core, &v, &one).await;
    let h = core.get("/api/history").await.json();
    let last = |e: &&Value| e["actor"]["name"] != "ovs-core";
    let older = h["entries"].as_array().unwrap().iter().rfind(last).unwrap()["id"].clone();
    relink(&core, &v, &two).await;
    let path = project(&core).await["assets"][&v]["path"].clone();
    let ask = json!({ "entryId": older, "actor": human() });
    let r = core.post("/api/undo", ask).await.json();
    let same = json!([format!("asset:{v}")]);
    assert_eq!((&r["undone"], &r["conflicts"]), (&json!(0), &same), "{r}");
    assert_eq!(project(&core).await["assets"][&v]["path"], path);
}
