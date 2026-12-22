//! Styles over HTTP: the list (with this project's pin), one style in full (its versions and what this PC has of its
//! needs), its reference pictures, create (pictures from a project asset, another style or a file on disk, never from
//! the OVS home), edit, copy, rename, delete (the user only), and pinning the open project to a version (`use`,
//! `stop-using`, one undoable step each). Every save, edit, copy, rename and removal sends a `styles` event with who
//! made it; `GET /api/status` carries the pinned style.
//!
//! The home is a temporary one; the project, the pictures and the names carry spaces and Korean.
use crate::common;

use std::path::PathBuf;

use common::*;
use serde_json::{Value, json};

/// A 1×1 PNG with `tag` after its end, so each picture can be told apart.
fn png(tag: &str) -> Vec<u8> {
    let mut b = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    b.extend_from_slice(tag.as_bytes());
    b
}

fn error(r: &Resp) -> Value {
    r.json()["error"].clone()
}

/// Writes a picture at `<tmp>/참고 그림/<name>` and returns its path.
fn picture_on_disk(core: &Core, name: &str, bytes: &[u8]) -> PathBuf {
    let dir = core.tmp.path().join("참고 그림");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

/// Opens a new project in a folder named `내 영상 프로젝트`; returns its folder.
async fn open_project(core: &Core) -> PathBuf {
    let dir = core
        .tmp
        .path()
        .join(format!("{:06x}", fastrand::u32(..0xffffff)))
        .join("내 영상 프로젝트");
    let r = core
        .post(
            "/api/project/create",
            json!({ "dir": dir, "name": "영상 Test" }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    dir
}

/// Adds picture asset `id` (a PNG in the project's `media/`, its file name with a space and Korean).
async fn put_picture_asset(core: &Core, dir: &std::path::Path, id: &str, bytes: &[u8]) {
    let media = dir.join("media");
    std::fs::create_dir_all(&media).unwrap();
    std::fs::write(media.join("배우 1.png"), bytes).unwrap();
    let asset = json!({
        "id": id, "path": "media/배우 1.png", "kind": "image", "durationFrames": 1, "srcFps": 30,
        "width": 1, "height": 1, "hasAudio": false, "vfr": false, "proxy": null, "meta": {}
    });
    let r = core
        .post(
            "/api/ops",
            json!({"actor": human(), "ops": [{"op": "addAsset", "asset": asset}]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

/// Creates style `name` with a document (it must be accepted): the answer.
async fn created(core: &Core, body: Value) -> Value {
    let r = core.post("/api/styles", body).await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

async fn neon(core: &Core) -> Value {
    created(
        core,
        json!({"name": "Neon", "doc": "# Look\nNeon lights.", "description": "bright city nights",
            "change": "first", "actor": human()}),
    )
    .await
}

async fn list(core: &Core) -> Value {
    let r = core.get("/api/styles").await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

async fn history(core: &Core) -> Vec<Value> {
    core.get("/api/history?summary=1").await.json()["entries"]
        .as_array()
        .unwrap()
        .clone()
}

async fn undo_last(core: &Core) {
    let last = history(core).await.last().unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let r = core
        .post("/api/undo", json!({"entryId": last, "actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

async fn pin(core: &Core) -> Value {
    core.get("/api/project").await.json()["project"]["stylePin"].clone()
}

#[tokio::test]
async fn create_list_get_and_read_a_ref() {
    let core = Core::boot().await;
    // No project is open: a style needs none.
    let cast = png("cast");
    let look = png("look");
    let cast_path = picture_on_disk(&core, "cast 1.png", &cast);
    let look_path = picture_on_disk(&core, "네온 look.png", &look);
    let s = created(
        &core,
        json!({
            "name": "Neon 네온", "description": "bright city nights", "doc": "# Look\nNeon lights.",
            "words": {"look": "neon, wet streets"}, "data": {"loudness": -14},
            "refs": [
                {"path": cast_path, "kind": "cast", "label": "민지"},
                {"path": look_path, "kind": "look", "label": "the look"}
            ],
            "needs": {"models": [{"id": "flux-dev", "name": "FLUX", "why": "pictures"}],
                "looks": [{"name": "Neon look", "why": "every picture"}],
                "techniques": [{"name": "Glow", "what": "adds glow"}], "voices": []},
            "change": "first", "actor": human()
        }),
    )
    .await;
    assert_eq!(s["id"], "neon");
    assert_eq!(s["name"], "Neon 네온");
    assert_eq!(s["version"], 1);
    assert_eq!(s["refs"].as_array().unwrap().len(), 2);
    assert_eq!(s["refs"][0]["kind"], "cast");
    assert_eq!(s["refs"][0]["label"], "민지");
    let look_file = s["refs"][1]["file"].as_str().unwrap().to_string();
    assert!(look_file.ends_with(".png"), "{look_file}");

    let l = list(&core).await;
    assert_eq!(l["pin"], Value::Null);
    let styles = l["styles"].as_array().unwrap();
    assert_eq!(styles.len(), 1);
    assert_eq!(
        styles[0],
        json!({"id": "neon", "name": "Neon 네온", "version": 1, "description": "bright city nights",
            "look": look_file, "change": "first", "at": s["at"]})
    );

    let r = core.get("/api/styles/neon").await;
    assert_eq!(r.status, 200, "{}", r.text());
    let g = r.json();
    assert_eq!(g["doc"], "# Look\nNeon lights.");
    assert_eq!(g["words"], json!({"look": "neon, wet streets"}));
    assert_eq!(g["data"], json!({"loudness": -14}));
    assert_eq!(g["versions"].as_array().unwrap().len(), 1);
    assert_eq!(g["versions"][0]["version"], 1);
    assert_eq!(g["versions"][0]["change"], "first");
    assert_eq!(g["versions"][0]["by"], human());
    // Nothing of the needs is on this PC.
    assert_eq!(
        g["have"],
        json!({"models": [{"name": "FLUX", "installed": false}], "looks": [{"name": "Neon look", "have": false}],
            "techniques": [{"name": "Glow", "have": false}]})
    );

    let r = core.get(&format!("/api/styles/neon/ref/{look_file}")).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("content-type").as_deref(), Some("image/png"));
    assert_eq!(r.body, look);
    for bad in [
        "/api/styles/neon/ref/style.json".to_string(),
        "/api/styles/neon/ref/..%2Fstyle.json".to_string(),
        format!("/api/styles/nope/ref/{look_file}"),
        format!("/api/styles/neon/ref/{}.png", "0".repeat(64)),
    ] {
        assert_eq!(core.get(&bad).await.status, 404, "{bad}");
    }
    assert_eq!(core.get("/api/styles/nope").await.status, 404);

    // A taken name, however it is cased or spaced.
    let r = core
        .post(
            "/api/styles",
            json!({"name": " neon 네온 ", "doc": "x", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "StyleExists");

    // A picture of another style.
    let r = core
        .post(
            "/api/styles",
            json!({"name": "Night", "doc": "x", "actor": human(),
                "refs": [{"styleRef": {"style": "neon", "file": look_file}, "kind": "look"}]}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["refs"][0]["file"], look_file);
    // One it does not have, or a key no ref takes.
    for bad in [
        json!({"styleRef": {"style": "neon", "file": format!("{}.png", "0".repeat(64))}}),
        json!({"path": cast_path, "colour": "red"}),
        json!({"path": cast_path, "kind": "poster"}),
        json!({"path": cast_path, "asset": "a"}),
    ] {
        let r = core
            .post(
                "/api/styles",
                json!({"name": "Bad", "doc": "x", "refs": [bad], "actor": human()}),
            )
            .await;
        assert_eq!(r.status, 400, "{bad}: {}", r.text());
        assert!(
            error(&r)["message"]
                .as_str()
                .unwrap()
                .starts_with("refs[0]"),
            "{}",
            r.text()
        );
    }
    // Not a picture, and a file that is not there.
    let text = picture_on_disk(&core, "글.png", b"just words");
    for p in [
        text,
        core.tmp.path().join("참고 그림").join("없는 그림.png"),
    ] {
        let r = core
            .post(
                "/api/styles",
                json!({"name": "Bad", "doc": "x", "refs": [{"path": p}], "actor": human()}),
            )
            .await;
        assert_eq!(r.status, 400, "{}", r.text());
        assert!(
            error(&r)["message"]
                .as_str()
                .unwrap()
                .starts_with("refs[0]")
        );
    }
    assert_eq!(list(&core).await["styles"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn create_from_a_project_asset_and_refuse_a_path_inside_the_home() {
    let core = Core::boot().await;
    // An asset needs an open project.
    let r = core
        .post(
            "/api/styles",
            json!({"name": "Cast", "doc": "x", "refs": [{"asset": "pic"}], "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(
        error(&r)["message"]
            .as_str()
            .unwrap()
            .starts_with("refs[0]")
    );

    let dir = open_project(&core).await;
    let bytes = png("배우");
    put_picture_asset(&core, &dir, "pic", &bytes).await;
    let s = created(
        &core,
        json!({"name": "Cast", "doc": "x", "refs": [{"asset": "pic", "kind": "cast", "label": "배우"}],
            "actor": human()}),
    )
    .await;
    let file = s["refs"][0]["file"].as_str().unwrap().to_string();
    let r = core.get(&format!("/api/styles/cast/ref/{file}")).await;
    assert_eq!(r.body, bytes);

    // A missing asset, and one that is not a picture.
    for a in ["nope", "av"] {
        if a == "av" {
            let r = core
                .post(
                    "/api/ops",
                    json!({"actor": human(), "ops": [{"op": "addAsset", "asset": asset_json()}]}),
                )
                .await;
            assert_eq!(r.status, 200, "{}", r.text());
        }
        let r = core
            .post(
                "/api/styles",
                json!({"name": "Other", "doc": "x", "refs": [{"asset": a}], "actor": human()}),
            )
            .await;
        assert_eq!(r.status, 400, "{a}: {}", r.text());
        assert!(
            error(&r)["message"]
                .as_str()
                .unwrap()
                .starts_with("refs[0]")
        );
    }

    // A picture inside the OVS home (it holds the API token and every style) is never read.
    let inside = core.home.path().join("내 그림.png");
    std::fs::write(&inside, png("home")).unwrap();
    let r = core
        .post(
            "/api/styles",
            json!({"name": "Home", "doc": "x", "refs": [{"path": "x"}, {"path": inside}], "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = core
        .post(
            "/api/styles",
            json!({"name": "Home", "doc": "x", "refs": [{"path": inside}], "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(
        error(&r)["message"]
            .as_str()
            .unwrap()
            .starts_with("refs[0]")
    );
    // Nor a picture a style keeps, by its path.
    let kept = core
        .home
        .path()
        .join("styles")
        .join("cast")
        .join("refs")
        .join(&file);
    assert!(kept.is_file());
    let r = core
        .post(
            "/api/styles",
            json!({"name": "Home", "doc": "x", "refs": [{"path": kept}], "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let names: Vec<Value> = list(&core).await["styles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].clone())
        .collect();
    assert_eq!(names, vec![json!("Cast")]);
}

#[tokio::test]
async fn edit_and_copy_and_rename_over_routes() {
    let core = Core::boot().await;
    let cast = picture_on_disk(&core, "cast 1.png", &png("cast"));
    let s = created(
        &core,
        json!({"name": "Neon", "doc": "v1", "refs": [{"path": cast, "kind": "cast"}], "change": "first",
            "actor": human()}),
    )
    .await;
    let kept = s["refs"][0]["file"].as_str().unwrap().to_string();

    // A new version needs a change line.
    let r = core
        .post(
            "/api/styles/neon/edit",
            json!({"doc": "v2", "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    let r = core
        .post(
            "/api/styles/nope/edit",
            json!({"doc": "v2", "change": "x", "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
    let r = core
        .post(
            "/api/styles/neon/edit",
            json!({"doc": "v2", "change": "brighter", "colour": "red", "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    // The whole new list: the kept picture by its file, and a new one.
    let look = picture_on_disk(&core, "look 2.png", &png("look"));
    let r = core
        .post(
            "/api/styles/neon/edit",
            json!({"doc": "v2", "change": "brighter", "description": "새 설명",
                "refs": [{"file": kept, "kind": "cast", "label": "민지"}, {"path": look, "kind": "look"}],
                "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let v2 = r.json();
    assert_eq!(v2["version"], 2);
    assert_eq!(v2["doc"], "v2");
    assert_eq!(v2["refs"][0]["file"], kept);
    assert_eq!(v2["refs"][0]["label"], "민지");
    assert_eq!(v2["by"], agent());

    let g = core.get("/api/styles/neon").await.json();
    let versions: Vec<Value> = g["versions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| json!({"version": v["version"], "change": v["change"], "by": v["by"]}))
        .collect();
    assert_eq!(
        versions,
        vec![
            json!({"version": 1, "change": "first", "by": human()}),
            json!({"version": 2, "change": "brighter", "by": agent()}),
        ]
    );
    assert!(g["versions"][0]["at"].is_string());
    let r = core.get("/api/styles/neon?version=1").await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["doc"], "v1");
    assert_eq!(r.json()["versions"].as_array().unwrap().len(), 2);
    assert_eq!(core.get("/api/styles/neon?version=9").await.status, 404);
    assert_eq!(core.get("/api/styles/neon?version=x").await.status, 400);

    // Save version 1 as a new style.
    let r = core
        .post(
            "/api/styles/neon/copy",
            json!({"name": "Neon 2", "version": 1, "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let c = r.json();
    assert_eq!(c["id"], "neon-2");
    assert_eq!(c["version"], 1);
    assert_eq!(c["doc"], "v1");
    assert_eq!(c["change"], "Saved from Neon version 1");
    // With fields changed at once.
    let r = core
        .post(
            "/api/styles/neon/copy",
            json!({"name": "Neon 3", "doc": "other", "change": "a darker one", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["doc"], "other");
    assert_eq!(r.json()["change"], "a darker one");
    let r = core
        .post(
            "/api/styles/neon/copy",
            json!({"name": " neon ", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "StyleExists");
    assert_eq!(
        core.post(
            "/api/styles/neon/copy",
            json!({"name": "Neon 9", "version": 9, "actor": human()})
        )
        .await
        .status,
        404
    );

    // Rename: every version, the id as it was.
    let r = core
        .post(
            "/api/styles/neon/rename",
            json!({"name": "Neon 밤", "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["id"], "neon");
    assert_eq!(r.json()["name"], "Neon 밤");
    assert_eq!(
        core.get("/api/styles/neon?version=1").await.json()["name"],
        "Neon 밤"
    );
    let r = core
        .post(
            "/api/styles/neon-2/rename",
            json!({"name": "neon 밤 ", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text());
    assert_eq!(error(&r)["code"], "StyleExists");
    let r = core
        .post("/api/styles/neon/rename", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
}

#[tokio::test]
async fn an_agent_cannot_delete_and_stopped_agents_cannot_write() {
    let core = Core::boot().await;
    neon(&core).await;
    let r = core
        .api(
            "DELETE",
            "/api/styles/neon",
            Some(json!({"actor": agent()})),
        )
        .await;
    assert_eq!(r.status, 403, "{}", r.text());
    assert!(core.get("/api/styles/neon").await.status == 200);
    let r = core
        .api(
            "DELETE",
            "/api/styles/neon",
            Some(json!({"actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json(), json!({"removed": "neon"}));
    assert_eq!(core.get("/api/styles/neon").await.status, 404);
    let r = core
        .api(
            "DELETE",
            "/api/styles/neon",
            Some(json!({"actor": human()})),
        )
        .await;
    assert_eq!(r.status, 404, "{}", r.text());

    neon(&core).await; // a new id: neon-2 (neon is retired)
    assert_eq!(
        core.post("/api/agent-work/stop", json!({})).await.status,
        200
    );
    let stopped = |r: &Resp| {
        assert_eq!(r.status, 409, "{}", r.text());
        assert_eq!(error(r)["code"], "Stopped");
    };
    stopped(
        &core
            .post(
                "/api/styles",
                json!({"name": "Agent", "doc": "x", "actor": agent()}),
            )
            .await,
    );
    stopped(
        &core
            .post(
                "/api/styles/neon-2/edit",
                json!({"doc": "x", "change": "y", "actor": agent()}),
            )
            .await,
    );
    stopped(
        &core
            .post(
                "/api/styles/neon-2/copy",
                json!({"name": "Agent copy", "actor": agent()}),
            )
            .await,
    );
    stopped(
        &core
            .post(
                "/api/styles/neon-2/rename",
                json!({"name": "Agent name", "actor": agent()}),
            )
            .await,
    );
    // The user's go on.
    created(&core, json!({"name": "Mine", "doc": "x", "actor": human()})).await;
}

#[tokio::test]
async fn use_pins_the_project_undo_unpins_and_a_new_version_shows_update_available() {
    let core = Core::boot().await;
    neon(&core).await;
    // Pinning needs a project.
    let r = core
        .post("/api/styles/neon/use", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(error(&r)["code"], "NoProject");

    open_project(&core).await;
    assert_eq!(pin(&core).await, Value::Null);
    let r = core
        .post("/api/styles/neon/use", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        r.json()["pin"],
        json!({"id": "neon", "name": "Neon", "version": 1, "updateAvailable": false, "deleted": false})
    );
    assert_eq!(pin(&core).await, json!({"id": "neon", "version": 1}));
    assert_eq!(
        history(&core).await.last().unwrap()["description"],
        "Use style Neon"
    );
    undo_last(&core).await;
    assert_eq!(pin(&core).await, Value::Null);
    let r = core
        .post("/api/styles/neon/use", json!({"actor": agent()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());

    // A new version does not move the pin.
    let r = core
        .post(
            "/api/styles/neon/edit",
            json!({"doc": "v2", "change": "brighter", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(pin(&core).await, json!({"id": "neon", "version": 1}));
    assert_eq!(
        list(&core).await["pin"],
        json!({"id": "neon", "name": "Neon", "version": 1, "updateAvailable": true, "deleted": false})
    );
    let r = core
        .post(
            "/api/styles/neon/use",
            json!({"version": 2, "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(pin(&core).await, json!({"id": "neon", "version": 2}));
    assert_eq!(
        history(&core).await.last().unwrap()["description"],
        "Update style Neon"
    );
    assert_eq!(list(&core).await["pin"]["updateAvailable"], false);
    undo_last(&core).await;
    assert_eq!(pin(&core).await, json!({"id": "neon", "version": 1}));

    // A version that is not there.
    let r = core
        .post(
            "/api/styles/neon/use",
            json!({"version": 7, "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
    assert_eq!(pin(&core).await, json!({"id": "neon", "version": 1}));

    // Stop using it.
    let r = core
        .post("/api/styles/stop-using", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["pin"], Value::Null);
    assert_eq!(pin(&core).await, Value::Null);
    assert_eq!(
        history(&core).await.last().unwrap()["description"],
        "Stop using style Neon"
    );
    undo_last(&core).await;
    assert_eq!(pin(&core).await, json!({"id": "neon", "version": 1}));
}

#[tokio::test]
async fn a_deleted_pinned_style_is_reported_and_use_answers_404() {
    let core = Core::boot().await;
    neon(&core).await;
    let dir = open_project(&core).await;
    let r = core
        .post("/api/styles/neon/use", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = core
        .api(
            "DELETE",
            "/api/styles/neon",
            Some(json!({"actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());

    let l = list(&core).await;
    assert_eq!(l["styles"], json!([]));
    assert_eq!(
        l["pin"],
        json!({"id": "neon", "name": "Neon", "version": 1, "updateAvailable": false, "deleted": true})
    );
    let r = core
        .post("/api/styles/neon/use", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
    assert!(
        error(&r)["message"].as_str().unwrap().contains("Neon"),
        "{}",
        r.text()
    );
    assert_eq!(pin(&core).await, json!({"id": "neon", "version": 1}));
    // Reading it says it was deleted, by its last name (not that there never was one).
    for path in ["/api/styles/neon", "/api/styles/neon?version=1"] {
        let r = core.get(path).await;
        assert_eq!(r.status, 404, "{path}: {}", r.text());
        assert_eq!(error(&r)["code"], "StyleDeleted", "{path}");
        assert_eq!(error(&r)["name"], "Neon", "{path}");
    }
    // The project still opens with it.
    let r = core.post("/api/project/open", json!({ "dir": dir })).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(list(&core).await["pin"]["deleted"], true);
    let s = core.get("/api/status").await.json();
    assert_eq!(
        s["style"],
        json!({"id": "neon", "name": "Neon", "version": 1})
    );
    // Stopping names it by its last name.
    let r = core
        .post("/api/styles/stop-using", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        history(&core).await.last().unwrap()["description"],
        "Stop using style Neon"
    );
    assert_eq!(list(&core).await["pin"], Value::Null);
}

/// "No such style" is one error everywhere: 404 `StyleNotFound` from read, edit, copy, rename, use, export and delete.
#[tokio::test]
async fn an_unknown_style_is_style_not_found_on_every_route() {
    let core = Core::boot().await;
    open_project(&core).await;
    let out = core.tmp.path().join("공유 폴더");
    std::fs::create_dir_all(&out).unwrap();
    let calls: Vec<(&str, &str, Option<Value>)> = vec![
        ("GET", "/api/styles/nope", None),
        ("GET", "/api/styles/nope?version=1", None),
        (
            "POST",
            "/api/styles/nope/edit",
            Some(json!({"doc": "x", "change": "y", "actor": human()})),
        ),
        (
            "POST",
            "/api/styles/nope/copy",
            Some(json!({"name": "Copy 복사", "actor": human()})),
        ),
        (
            "POST",
            "/api/styles/nope/rename",
            Some(json!({"name": "New 새 이름", "actor": human()})),
        ),
        (
            "POST",
            "/api/styles/nope/use",
            Some(json!({"actor": human()})),
        ),
        (
            "POST",
            "/api/styles/nope/export",
            Some(json!({"path": out.join("없는 스타일.ovsstyle"), "actor": human()})),
        ),
        (
            "DELETE",
            "/api/styles/nope",
            Some(json!({"actor": human()})),
        ),
    ];
    for (method, path, body) in calls {
        let r = core.api(method, path, body).await;
        assert_eq!(r.status, 404, "{method} {path}: {}", r.text());
        assert_eq!(error(&r)["code"], "StyleNotFound", "{method} {path}");
        assert_eq!(error(&r)["style"], "nope", "{method} {path}");
    }
    assert_eq!(list(&core).await["styles"], json!([]));
}

#[tokio::test]
async fn every_write_emits_a_styles_event() {
    let core = Core::boot().await;
    let mut ev = core.events().await;
    let is_styles =
        |kind: &'static str| move |v: &Value| v["type"] == "styles" && v["actor"]["kind"] == kind;
    // Each event says which style it touched and how, so a client names the right one however close two writes are.
    let touched = |e: &Value, style: &str, what: &str| {
        assert_eq!(
            (e["style"].as_str(), e["what"].as_str()),
            (Some(style), Some(what)),
            "{e}"
        );
    };
    neon(&core).await;
    touched(&ev.wait_for(is_styles("human")).await, "neon", "created");
    let r = core
        .post(
            "/api/styles/neon/edit",
            json!({"doc": "v2", "change": "brighter", "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let e = ev.wait_for(is_styles("agent")).await;
    assert_eq!(e["actor"], agent());
    touched(&e, "neon", "edited");
    let r = core
        .post(
            "/api/styles/neon/copy",
            json!({"name": "Copy", "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    touched(&ev.wait_for(is_styles("agent")).await, "copy", "copied");
    let r = core
        .post(
            "/api/styles/copy/rename",
            json!({"name": "Copy 2", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    touched(&ev.wait_for(is_styles("human")).await, "copy", "renamed");
    let r = core
        .api(
            "DELETE",
            "/api/styles/copy",
            Some(json!({"actor": human()})),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    touched(&ev.wait_for(is_styles("human")).await, "copy", "removed");
    // An import names the new style.
    let dir = core.tmp.path().join("내 스타일 파일");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("네온 스타일.ovsstyle");
    let r = core
        .post("/api/styles/neon/export", json!({"path": file}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = core
        .post(
            "/api/styles/import",
            json!({"path": file, "name": "받은 네온", "actor": agent()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    touched(&ev.wait_for(is_styles("agent")).await, &id, "imported");
    // A refused write sends nothing.
    let r = core
        .post(
            "/api/styles/neon/edit",
            json!({"doc": "v3", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 400);
    assert!(
        !ev.collect(300).await.iter().any(|v| v["type"] == "styles"),
        "a refused edit sent a styles event"
    );
}

#[tokio::test]
async fn status_carries_the_pinned_style() {
    let core = Core::boot().await;
    assert_eq!(core.get("/api/status").await.json()["style"], Value::Null);
    neon(&core).await;
    open_project(&core).await;
    assert_eq!(core.get("/api/status").await.json()["style"], Value::Null);
    let r = core
        .post("/api/styles/neon/use", json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        core.get("/api/status").await.json()["style"],
        json!({"id": "neon", "name": "Neon", "version": 1})
    );
    let r = core
        .post(
            "/api/styles/neon/rename",
            json!({"name": "Neon 네온", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        core.get("/api/status").await.json()["style"]["name"],
        "Neon 네온"
    );
}

/// The width and height a PNG says in its header.
fn png_size(b: &[u8]) -> (u32, u32) {
    assert_eq!(&b[..8], b"\x89PNG\r\n\x1a\n", "not a PNG");
    let n = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    (n(16), n(20))
}

/// `?max=` makes a picture small for an agent to look at (`list_styles`): a PNG at most that many pixels on its long
/// side, its shape kept, never made bigger. Needs ffmpeg (`OVS_FFMPEG`).
#[tokio::test]
async fn a_ref_comes_small_with_max() {
    let core = Core::boot().await;
    let dir = core.tmp.path().join("참고 그림");
    std::fs::create_dir_all(&dir).unwrap();
    let make = |name: &str, size: &str| {
        let p = dir.join(name);
        let ok =
            std::process::Command::new(ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)"))
                .args([
                    "-y",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                ])
                .arg(format!("color=c=red:s={size}"))
                .args(["-frames:v", "1"])
                .arg(&p)
                .status()
                .unwrap();
        assert!(ok.success());
        p
    };
    let wide = make("넓은 그림 1.png", "600x300");
    let small = make("작은 그림.jpg", "100x50");
    let s = created(
        &core,
        json!({"name": "Big", "doc": "x", "refs": [
            {"path": wide, "kind": "look"}, {"path": small, "kind": "cast"}
        ], "actor": human()}),
    )
    .await;
    let (wide_file, small_file) = (
        s["refs"][0]["file"].as_str().unwrap().to_string(),
        s["refs"][1]["file"].as_str().unwrap().to_string(),
    );
    assert!(small_file.ends_with(".jpg"), "{small_file}");
    let r = core
        .get(&format!("/api/styles/big/ref/{wide_file}?max=512"))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("content-type").as_deref(), Some("image/png"));
    assert_eq!(png_size(&r.body), (512, 256));
    // A small one keeps its size (as a PNG).
    let r = core
        .get(&format!("/api/styles/big/ref/{small_file}?max=512"))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("content-type").as_deref(), Some("image/png"));
    assert_eq!(png_size(&r.body), (100, 50));
    // Without max, the file as kept.
    let r = core.get(&format!("/api/styles/big/ref/{wide_file}")).await;
    assert_eq!(png_size(&r.body), (600, 300));
    for bad in ["?max=0", "?max=x"] {
        let r = core
            .get(&format!("/api/styles/big/ref/{wide_file}{bad}"))
            .await;
        assert_eq!(r.status, 400, "{bad}: {}", r.text());
    }
    assert_eq!(
        core.get(&format!("/api/styles/nope/ref/{wide_file}?max=512"))
            .await
            .status,
        404
    );
}

/// Makes a one-frame picture `name` in `<tmp>/참고 그림` from ffmpeg's `lavfi` source `src`.
fn lavfi_picture(core: &Core, name: &str, src: &str, extra: &[&str]) -> PathBuf {
    let dir = core.tmp.path().join("참고 그림");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    let ok = std::process::Command::new(ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)"))
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
        ])
        .arg(src)
        .args(["-frames:v", "1"])
        .args(extra)
        .arg(&p)
        .status()
        .unwrap();
    assert!(ok.success(), "ffmpeg made no {name}");
    p
}

/// `?max=` on what a style may carry: a tall PNG with see-through parts keeps its shape and its alpha, a WebP is read,
/// a `max` past 8192 is held there (never made bigger), and a picture over 8192×8192 pixels is refused by ffmpeg's
/// pixel limit instead of being decoded whole. Needs ffmpeg (`OVS_FFMPEG`).
#[tokio::test]
async fn a_small_ref_keeps_alpha_reads_webp_and_refuses_a_huge_picture() {
    let core = Core::boot().await;
    let tall = lavfi_picture(
        &core,
        "긴 그림 1.png",
        "color=c=red@0.5:s=300x600,format=rgba",
        &[],
    );
    // OVS's ffmpeg reads WebP and does not write it: a VP8 keyframe in the file's frame is one.
    let vp8 = lavfi_picture(
        &core,
        "frame.vp8",
        "color=c=blue:s=400x200",
        &["-c:v", "libvpx", "-f", "rawvideo"],
    );
    let vp8 = std::fs::read(vp8).unwrap();
    let (size, pad) = (vp8.len() as u32, vp8.len() % 2);
    let mut file = b"RIFF".to_vec();
    file.extend((12 + size + pad as u32).to_le_bytes());
    file.extend(b"WEBPVP8 ");
    file.extend(size.to_le_bytes());
    file.extend(&vp8);
    file.extend(&[0][..pad]);
    let webp = tall.with_file_name("웹 그림.webp");
    std::fs::write(&webp, file).unwrap();
    let huge = lavfi_picture(
        &core,
        "아주 큰 그림.png",
        "color=c=gray:s=8200x8200",
        &["-pix_fmt", "gray", "-compression_level", "9"],
    );
    let s = created(
        &core,
        json!({"name": "Pictures", "doc": "x", "refs": [
            {"path": tall, "kind": "cast"}, {"path": webp, "kind": "look"}, {"path": huge, "kind": "other"}
        ], "actor": human()}),
    )
    .await;
    let file = |i: usize| s["refs"][i]["file"].as_str().unwrap().to_string();
    let (tall_file, webp_file, huge_file) = (file(0), file(1), file(2));
    assert!(webp_file.ends_with(".webp"), "{webp_file}");
    async fn small(core: &Core, f: &str, max: &str) -> Resp {
        core.get(&format!("/api/styles/pictures/ref/{f}?max={max}"))
            .await
    }
    let r = small(&core, &tall_file, "512").await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("content-type").as_deref(), Some("image/png"));
    assert_eq!(png_size(&r.body), (256, 512));
    // Colour type 6: RGBA, the see-through parts kept.
    assert_eq!(r.body[25], 6, "the alpha was lost");
    let r = small(&core, &webp_file, "100").await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(png_size(&r.body), (100, 50));
    // Past 8192: held there, and a picture smaller than that keeps its size.
    let r = small(&core, &tall_file, "99999").await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(png_size(&r.body), (300, 600));
    // Over 8192×8192 pixels: ffmpeg refuses to decode it (`-max_pixels`); the file itself is still there as kept.
    let r = small(&core, &huge_file, "512").await;
    assert_eq!(r.status, 500, "{}", r.text());
    let r = core
        .get(&format!("/api/styles/pictures/ref/{huge_file}"))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(png_size(&r.body), (8200, 8200));
}

#[tokio::test]
async fn create_with_a_style_pins_its_newest_version() {
    let core = Core::boot().await;
    neon(&core).await;
    // A second version: the pin goes to the newest.
    let r = core
        .post(
            "/api/styles/neon/edit",
            json!({"doc": "# Look\nNeon, brighter.", "change": "second", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let dir = core
        .tmp
        .path()
        .join("새 프로젝트 폴더")
        .join("스타일 있는 영상");
    // An unknown style: 404 before any project is made.
    let r = core
        .post(
            "/api/project/create",
            json!({ "dir": dir, "name": "영상", "style": "nope" }),
        )
        .await;
    assert_eq!(r.status, 404, "{}", r.text());
    assert_eq!(error(&r)["code"], "StyleNotFound");
    assert!(!dir.join("project.json").exists());
    let r = core
        .post(
            "/api/project/create",
            json!({ "dir": dir, "name": "영상", "style": "neon" }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(pin(&core).await, json!({"id": "neon", "version": 2}));
    assert_eq!(
        history(&core).await.last().unwrap()["description"],
        "Use style Neon"
    );
}
