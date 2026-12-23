//! Several timelines in one project: the list and the open one over HTTP, and what works on the open one.
use crate::common::{Core, Resp, agent, clip_op, human, items_of};
use serde_json::{Value, json};

async fn change(core: &Core, body: Value) -> Resp {
    core.post("/api/timelines", body).await
}

async fn done(core: &Core, body: Value) -> Value {
    let r = change(core, body).await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

async fn list(core: &Core) -> Value {
    core.get("/api/timelines").await.json()
}

fn names(v: &Value) -> Vec<&str> {
    let all = v["timelines"].as_array().unwrap();
    all.iter().map(|t| t["name"].as_str().unwrap()).collect()
}

async fn ops(core: &Core, ops: Value) -> Value {
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": ops }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

async fn undo_last(core: &Core) {
    let h = core.get("/api/history?summary=1").await.json();
    let last = h["entries"].as_array().unwrap().last().unwrap()["id"].clone();
    let r = core
        .post("/api/undo", json!({ "entryId": last, "actor": human() }))
        .await;
    assert_eq!(r.json()["conflicts"], json!([]), "{}", r.text());
}

/// A project whose main timeline holds clip `c1` of asset `av`.
async fn with_clip(core: &Core) -> (std::path::PathBuf, String, String) {
    let (dir, seq, v1) = core.with_project().await;
    ops(core, json!([clip_op(&seq, &v1, "c1", 0, 30)])).await;
    (dir, seq, v1)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_one_opens_and_is_remembered_with_the_project() {
    let core = Core::boot().await;
    let (dir, main, _) = with_clip(&core).await;
    assert_eq!(
        list(&core).await["timelines"],
        json!([{ "id": main, "name": "Main", "width": 1920, "height": 1080, "lengthSec": 1.0, "clips": 1, "open": true, "main": true }])
    );
    let r = done(&core, json!({ "do": "new", "actor": human() })).await;
    let two = r["timeline"].as_str().unwrap().to_string();
    assert_eq!(names(&r), ["Main", "Timeline 2"]);
    assert_eq!(r["open"], two);
    assert_eq!(
        core.get("/api/project").await.json()["openSequence"],
        two.as_str()
    );
    let tracks = core.get(&format!("/api/sequence/{two}")).await.json()["tracks"].clone();
    let kinds: Vec<&str> = (tracks.as_array().unwrap().iter())
        .map(|t| t["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["video", "audio", "caption"]);

    // Looking at another is no edit: the revision and the history stay.
    let rev = core.get("/api/project").await.json()["rev"].clone();
    let mut events = core.events().await;
    done(&core, json!({ "do": "open", "timeline": main })).await;
    let e = events.wait_for(|e| e["type"] == "timeline").await;
    assert_eq!(e["sequence"], main.as_str());
    assert_eq!(core.get("/api/project").await.json()["rev"], rev);

    done(&core, json!({ "do": "open", "timeline": "timeline 2" })).await;
    core.open(&dir).await;
    assert_eq!(list(&core).await["open"], two);

    // Undone, it is gone, and the main one is open in its place.
    undo_last(&core).await;
    let l = list(&core).await;
    assert_eq!((names(&l), &l["open"]), (vec!["Main"], &json!(main)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copy_has_ids_of_its_own_and_ties_its_own_parts() {
    let core = Core::boot().await;
    let (_, main, v1) = with_clip(&core).await;
    let mut linked = clip_op(&main, &v1, "c2", 30, 30);
    linked["item"]["link"] = json!("l1");
    linked["item"]["linkedTo"] = json!("c1");
    ops(
        &core,
        json!([
            linked,
            { "op": "addMarker", "sequence": main, "marker": { "id": "mk", "at": 3, "label": "x", "kind": "marker" } },
            { "op": "addComment", "sequence": main, "comment": { "id": "cm", "at": 3, "region": null, "drawing": null, "itemIds": ["c1"], "text": "Shorter", "screenshot": null, "author": "me", "status": "pending", "resolution": null, "createdAt": "2026-12-23T00:00:00Z" } },
            { "op": "setItem", "sequence": main, "item": "c1", "patch": { "transition": { "kind": "dissolve", "to": "c2", "length": 10 } } },
        ]),
    )
    .await;
    let r = done(&core, json!({ "do": "duplicate", "actor": human() })).await;
    assert_eq!(names(&r), ["Main", "Main copy"]);
    let copy = core
        .get(&format!(
            "/api/sequence/{}",
            r["timeline"].as_str().unwrap()
        ))
        .await
        .json();
    let items = items_of(&copy);
    assert_eq!(items.len(), 2);
    assert!(
        items.iter().all(|i| i["id"] != "c1" && i["id"] != "c2"),
        "{items:?}"
    );
    assert_eq!(items[1]["linkedTo"], items[0]["id"]);
    assert_eq!(items[0]["transition"]["to"], items[1]["id"]);
    assert_ne!(items[1]["link"], "l1");
    assert_eq!(copy["comments"], json!([]));
    assert_eq!(copy["markers"].as_array().unwrap().len(), 1);
    assert_ne!(copy["markers"][0]["id"], "mk");
    // A clip is found wherever it lies.
    let id = items[0]["id"].as_str().unwrap();
    let found = core.get(&format!("/api/item/{id}")).await.json();
    assert_eq!(found["sequence"], r["timeline"]);
    assert_eq!(
        core.get("/api/item/c1").await.json()["sequence"],
        main.as_str()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_one_that_lies_in_another_asks_first_and_takes_its_clips_out() {
    let core = Core::boot().await;
    let (_, main, v1) = with_clip(&core).await;
    let r = done(
        &core,
        json!({ "do": "duplicate", "name": "Intro", "actor": human() }),
    )
    .await;
    let intro = r["timeline"].as_str().unwrap().to_string();
    let nest = |id: &str, at: i64| json!({ "op": "addItem", "sequence": main, "track": v1, "item": { "id": id, "type": "sequence", "start": at, "sequence": intro, "in": 0, "out": 30 } });
    ops(&core, json!([nest("n1", 100), nest("n2", 200)])).await;

    let r = change(
        &core,
        json!({ "do": "delete", "timeline": "Intro", "actor": human() }),
    )
    .await;
    assert_eq!(r.status, 409);
    let e = &r.json()["error"];
    assert_eq!(e["code"], "InUse");
    assert!(e["message"].as_str().unwrap().contains("Main"), "{e}");
    assert_eq!(
        e["usedIn"],
        json!([{ "timeline": main, "item": "n1" }, { "timeline": main, "item": "n2" }])
    );

    let r = done(
        &core,
        json!({ "do": "delete", "timeline": "Intro", "evenIfUsed": true, "actor": human() }),
    )
    .await;
    assert_eq!((names(&r), &r["open"]), (vec!["Main"], &json!(main)));
    let left = core.get(&format!("/api/sequence/{main}")).await.json();
    assert_eq!(items_of(&left).len(), 1);

    undo_last(&core).await;
    let l = list(&core).await;
    assert_eq!(names(&l), ["Main", "Intro"]);
    assert_eq!(l["timelines"][1]["usedIn"].as_array().unwrap().len(), 2);
    let back = core.get(&format!("/api/sequence/{intro}")).await.json();
    assert_eq!(items_of(&back).len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_main_one_can_go_while_another_is_left_and_the_last_one_never() {
    let core = Core::boot().await;
    let (_, main, _) = with_clip(&core).await;
    let r = change(&core, json!({ "do": "delete", "actor": human() })).await;
    assert!(r.status >= 400, "{}", r.text());
    let r = done(
        &core,
        json!({ "do": "new", "name": "Short", "actor": human() }),
    )
    .await;
    let short = r["timeline"].clone();
    let r = done(
        &core,
        json!({ "do": "delete", "timeline": main, "actor": human() }),
    )
    .await;
    assert_eq!(names(&r), ["Short"]);
    assert_eq!(r["timelines"][0]["main"], true);
    assert_eq!(
        core.get("/api/project").await.json()["project"]["mainSequence"],
        short
    );
    undo_last(&core).await;
    let l = list(&core).await;
    assert_eq!(names(&l), ["Main", "Short"]);
    assert_eq!(l["timelines"][0]["main"], true);
    // What only an undo may say is refused from outside.
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": [{ "op": "addSequence", "main": true, "sequence": { "id": "qx", "name": "X", "tracks": [], "markers": [], "comments": [] } }] }))
        .await;
    assert_eq!(r.status, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn renames_and_refuses_an_empty_name_and_what_it_does_not_know() {
    let core = Core::boot().await;
    let (_, main, _) = with_clip(&core).await;
    let r = done(
        &core,
        json!({ "do": "rename", "name": " Film ", "actor": human() }),
    )
    .await;
    assert_eq!(names(&r), ["Film"]);
    undo_last(&core).await;
    assert_eq!(names(&list(&core).await), ["Main"]);
    for (body, status) in [
        (json!({ "do": "rename", "actor": human() }), 400),
        (json!({ "do": "rename", "name": "  " }), 400),
        (json!({ "do": "copy" }), 400),
        (json!({ "do": "open", "timeline": "nope" }), 404),
    ] {
        assert_eq!(change(&core, body.clone()).await.status, status, "{body}");
    }
    assert_eq!(list(&core).await["open"], main.as_str());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_begins_on_the_open_one_and_a_person_may_look_at_another() {
    let core = Core::boot().await;
    let (_, main, _) = with_clip(&core).await;
    let two = done(&core, json!({ "do": "new", "actor": human() })).await["timeline"].clone();
    let run = core
        .post(
            "/api/runs",
            json!({ "actor": agent(), "description": "cut" }),
        )
        .await
        .json();
    assert_eq!(run["timeline"], two);
    done(
        &core,
        json!({ "do": "open", "timeline": main, "actor": human() }),
    )
    .await;
    assert_eq!(list(&core).await["open"], main.as_str());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_version_in_another_shape_leaves_the_film_alone() {
    let core = Core::boot().await;
    let (dir, main, v1) = with_clip(&core).await;
    // A timeline that lies in the film goes along as a copy, and keeps the film's shape itself.
    let intro =
        done(&core, json!({ "do": "duplicate", "name": "Intro" })).await["timeline"].clone();
    ops(
        &core,
        json!([{ "op": "addItem", "sequence": main, "track": v1, "item": { "id": "n1", "type": "sequence", "start": 100, "sequence": intro, "in": 0, "out": 30 } }]),
    )
    .await;
    let before = core.get(&format!("/api/sequence/{main}")).await.json()["tracks"].clone();
    let r = done(
        &core,
        json!({ "do": "duplicate", "timeline": main, "width": 1080, "height": 1920, "actor": human() }),
    )
    .await;
    assert_eq!(names(&r), ["Main", "Main 9:16", "Intro 9:16", "Intro"]);
    let sizes: Vec<_> = (r["timelines"].as_array().unwrap().iter())
        .map(|t| (t["width"].clone(), t["height"].clone()))
        .collect();
    let (wide, tall) = ((json!(1920), json!(1080)), (json!(1080), json!(1920)));
    assert_eq!(sizes, [wide.clone(), tall.clone(), tall, wide]);
    let short = r["timeline"].as_str().unwrap().to_string();
    assert_eq!(r["open"], short.as_str());
    let made = core.get(&format!("/api/sequence/{short}")).await.json();
    assert_eq!(made["size"], json!({ "width": 1080, "height": 1920 }));
    // The picture fills the new frame.
    let items = items_of(&made);
    let clip = items.iter().find(|i| i["type"] == "clip").unwrap();
    assert!(clip["transform"]["scale"].as_f64().unwrap() > 3.0, "{clip}");
    let nested = items.iter().find(|i| i["type"] == "sequence").unwrap();
    assert_eq!(nested["sequence"], r["timelines"][2]["id"]);
    let after = core.get(&format!("/api/sequence/{main}")).await.json()["tracks"].clone();
    assert_eq!(before, after);
    let p = core.get("/api/project").await.json()["project"].clone();
    assert_eq!((&p["width"], &p["schema"]), (&json!(1920), &json!(1)));

    // Read again it is the same, and written as a project older versions do not take for one of theirs.
    core.open(&dir).await;
    assert_eq!(
        core.get(&format!("/api/sequence/{short}")).await.json()["size"],
        made["size"]
    );
    let file: Value =
        serde_json::from_slice(&std::fs::read(dir.join("project.json")).unwrap()).unwrap();
    assert_eq!(file["schema"], 3);

    // The film cannot take one of another shape in.
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": [{ "op": "addItem", "sequence": main, "track": v1, "item": { "type": "sequence", "start": 900, "sequence": short, "in": 0, "out": 30 } }] }))
        .await;
    assert!(r.status >= 400, "{}", r.text());

    undo_last(&core).await;
    assert_eq!(names(&list(&core).await), ["Main", "Intro"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_size_of_its_own_and_back() {
    let core = Core::boot().await;
    let (_, main, _) = with_clip(&core).await;
    done(
        &core,
        json!({ "do": "new", "name": "Short", "actor": human() }),
    )
    .await;
    let r = done(
        &core,
        json!({ "do": "resize", "width": 1080, "height": 1080, "actor": human() }),
    )
    .await;
    assert_eq!(r["timelines"][1]["width"], 1080);
    assert_eq!(r["timelines"][0]["width"], 1920);
    // An export of it takes its shape: the short side it has is one to choose, whatever the project's is.
    done(
        &core,
        json!({ "do": "resize", "width": 200, "height": 400, "actor": human() }),
    )
    .await;
    let odd = json!({ "outFile": "x.mp4", "size": 200, "sequence": main });
    assert_eq!(core.post("/api/render", odd).await.status, 400);
    undo_last(&core).await;
    assert_eq!(list(&core).await["timelines"][1]["width"], 1080);
    for body in [
        json!({ "do": "resize", "width": 1080 }),
        json!({ "do": "resize" }),
        json!({ "do": "duplicate", "width": 1080, "height": 9000 }),
    ] {
        assert_eq!(change(&core, body.clone()).await.status, 400, "{body}");
    }
}
