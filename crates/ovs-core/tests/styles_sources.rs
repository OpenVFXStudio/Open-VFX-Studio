//! What a project offers for "save as style" (`GET /api/styles/sources`) and reading a past conversation
//! (`GET /api/chat/conversations/{id}`). The home is a temporary one; the project's folder carries spaces and Korean.
use crate::common;

use std::path::PathBuf;

use common::*;
use ovs_core::chat::conversations::{Kept, Scope, save};
use ovs_core::chat::{ChatEntry, EntryRole};
use serde_json::{Value, json};

async fn open_project(core: &Core, name: &str) -> (PathBuf, String) {
    let dir = core
        .tmp
        .path()
        .join(format!("{:06x}", fastrand::u32(..0xffffff)))
        .join("내 영상 프로젝트");
    let r = core
        .post("/api/project/create", json!({ "dir": dir, "name": name }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let p = core.get("/api/project").await.json();
    (dir, p["project"]["id"].as_str().unwrap().to_string())
}

fn entry(n: usize, role: EntryRole, text: &str) -> ChatEntry {
    ChatEntry {
        id: format!("e{n}"),
        role,
        text: text.to_string(),
        tool: None,
        permission: None,
        parent: None,
        at: format!("2026-12-01T10:{:02}:00.000Z", n % 60),
    }
}

fn keep(core: &Core, project: &str, id: &str, entries: Vec<ChatEntry>) {
    save(
        core.home.path(),
        &Scope::Project(project.to_string()),
        id,
        &Kept {
            session_id: None,
            entries,
        },
        Some("claude"),
    )
    .unwrap();
}

fn card(model: &str, look: Option<&str>) -> Value {
    let mut c = json!({
        "v": 1, "model": model, "modelName": format!("{model} name"), "quality": "best", "addons": [],
        "inputs": {}, "engine": {}, "at": 1
    });
    if let Some(l) = look {
        c["look"] = json!({"id": l, "version": 1});
    }
    c
}

fn generated(id: &str, recipe: Value) -> Value {
    json!({"op": "addAsset", "asset": {
        "id": id, "path": format!("media/{id}.mp4"), "kind": "video", "durationFrames": 300, "srcFps": 30,
        "width": 64, "height": 36, "hasAudio": false, "vfr": false, "proxy": null, "meta": {"recipe": recipe}}})
}

async fn ops(core: &Core, ops: Vec<Value>) {
    let r = core
        .post("/api/ops", json!({"actor": human(), "ops": ops}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
}

async fn sources(core: &Core) -> Value {
    let r = core.get("/api/styles/sources").await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

#[tokio::test]
async fn sources_count_what_was_made_and_the_timeline() {
    let core = Core::boot().await;
    let (_dir, _id) = open_project(&core, "영상 Test").await;
    let seq = core.get("/api/project").await.json()["project"]["mainSequence"]
        .as_str()
        .unwrap()
        .to_string();
    ops(
        &core,
        vec![
            generated("g1", card("flux", Some("neon"))),
            generated("g2", card("flux", Some("neon"))),
            generated("g3", card("wan", None)),
            json!({"op": "addTrack", "sequence": seq, "kind": "video", "name": "V9", "id": "tv9"}),
            json!({"op": "addTrack", "sequence": seq, "kind": "caption", "name": "CC", "id": "tcc"}),
            json!({"op": "addItem", "sequence": seq, "track": "tv9", "item": {"id": "c1", "type": "clip", "asset": "g1",
                "start": 0, "in": 0, "out": 60, "volumeDb": 0, "transform": transform()}}),
            json!({"op": "addItem", "sequence": seq, "track": "tv9", "item": {"id": "c2", "type": "clip", "asset": "g2",
                "start": 60, "in": 0, "out": 150, "volumeDb": 0, "transform": transform()}}),
            json!({"op": "addItem", "sequence": seq, "track": "tv9", "item": {"id": "s1", "type": "scene", "start": 210,
                "src": "scenes/title.tsx", "duration": 30, "props": {}, "transform": transform()}}),
            json!({"op": "addItem", "sequence": seq, "track": "tcc", "item": {"type": "caption", "start": 0,
                "duration": 30, "text": "Hi", "style": "bold"}}),
            json!({"op": "addItem", "sequence": seq, "track": "tcc", "item": {"type": "caption", "start": 30,
                "duration": 30, "text": "There", "style": "bold"}}),
        ],
    )
    .await;
    let s = sources(&core).await;

    assert_eq!(s["project"]["name"], "영상 Test");
    assert!(s["project"]["fps"].is_number() && s["project"]["width"].is_number());
    assert_eq!(s["style"], Value::Null);

    let made = s["made"].as_array().unwrap();
    assert_eq!(made.len(), 2, "{made:?}");
    let flux = made.iter().find(|m| m["model"] == "flux").unwrap();
    assert_eq!(flux["count"], 2);
    assert_eq!(flux["quality"], "best");
    assert_eq!(flux["looks"][0]["id"], "neon");
    assert_eq!(flux["techniques"], json!([]));
    assert_eq!(flux["addons"], json!([]));
    let wan = made.iter().find(|m| m["model"] == "wan").unwrap();
    assert_eq!(wan["count"], 1);
    assert_eq!(wan["looks"], json!([]));

    let t = &s["timeline"];
    assert_eq!(t["scenes"], 1);
    assert_eq!(t["clips"], 2);
    assert_eq!(t["medianClipSec"], 3.5);
    assert_eq!(t["longestClipSec"], 5.0);
    assert_eq!(t["captions"], json!([{"style": "bold", "count": 2}]));
    assert_eq!(t["sceneFiles"], json!(["scenes/title.tsx"]));
    assert!(t["tracks"].as_array().unwrap().len() >= 2);
}

#[tokio::test]
async fn sources_keep_the_pin_edits_runs_and_comments() {
    let core = Core::boot().await;
    let (_dir, _id) = open_project(&core, "Pinned").await;
    let r = core
        .post(
            "/api/styles",
            json!({"name": "Plain 스타일", "doc": "# Plain", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let sid = r.json()["id"].as_str().unwrap().to_string();
    let r = core
        .post(&format!("/api/styles/{sid}/use"), json!({"actor": human()}))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    ops(&core, vec![generated("g1", card("flux", None))]).await;
    let s = sources(&core).await;
    assert_eq!(s["style"]["id"], sid);
    assert_eq!(s["style"]["name"], "Plain 스타일");
    assert_eq!(s["style"]["version"], 1);
    let edits = s["edits"].as_array().unwrap();
    assert!(
        edits
            .iter()
            .any(|e| e.as_str().unwrap().contains("Plain 스타일")),
        "{edits:?}"
    );
    assert!(s["runs"].is_array() && s["comments"].is_array());
}

#[tokio::test]
async fn sources_keep_user_and_agent_words_only() {
    let core = Core::boot().await;
    let (_dir, id) = open_project(&core, "Talk").await;
    let mut tool = entry(3, EntryRole::Tool, "ran add_clip");
    tool.tool = None;
    keep(
        &core,
        &id,
        "c0001",
        vec![
            entry(1, EntryRole::User, "make it warm"),
            entry(2, EntryRole::Thought, "hmm, secret thinking"),
            tool,
            entry(4, EntryRole::Notice, "a notice"),
            entry(5, EntryRole::Agent, "done, warmer now"),
        ],
    );
    let s = sources(&core).await;
    let convs = s["conversations"].as_array().unwrap();
    assert_eq!(convs.len(), 1);
    assert_eq!(convs[0]["id"], "c0001");
    assert_eq!(convs[0]["title"], "make it warm");
    let m = convs[0]["messages"].as_array().unwrap();
    assert_eq!(m.len(), 2, "{m:?}");
    assert_eq!(m[0]["role"], "user");
    assert_eq!(m[0]["text"], "make it warm");
    assert_eq!(m[1]["role"], "agent");
    let all = s["conversations"].to_string();
    assert!(!all.contains("secret thinking") && !all.contains("ran add_clip"));
}

#[tokio::test]
async fn sources_cut_long_talk_at_200_kb_newest_first() {
    let core = Core::boot().await;
    let (_dir, id) = open_project(&core, "Long").await;
    let block = "가".repeat(3000); // 9,000 bytes
    let old: Vec<ChatEntry> = (0..15)
        .map(|n| entry(n + 1, EntryRole::User, &format!("old{n} {block}")))
        .collect();
    keep(&core, &id, "c0001", old);
    std::thread::sleep(std::time::Duration::from_millis(30));
    let newer: Vec<ChatEntry> = (0..15)
        .map(|n| entry(n + 1, EntryRole::Agent, &format!("new{n} {block}")))
        .collect();
    keep(&core, &id, "c0002", newer);
    let s = sources(&core).await;
    let convs = s["conversations"].as_array().unwrap();
    assert_eq!(convs[0]["id"], "c0002", "newest conversation first");
    let total: usize = convs
        .iter()
        .flat_map(|c| c["messages"].as_array().unwrap())
        .map(|m| m["text"].as_str().unwrap().len())
        .sum();
    assert!(total <= 200 * 1024, "{total}");
    assert!(total > 150 * 1024, "{total}");
    // 22 whole messages fit; the newest are kept: all 15 of the newer one, and the newest of the older.
    let first = convs[0]["messages"].as_array().unwrap();
    assert_eq!(first.len(), 15);
    assert!(first[14]["text"].as_str().unwrap().starts_with("new14 "));
    let second = convs[1]["messages"].as_array().unwrap();
    assert!(second.len() < 15 && !second.is_empty());
    assert!(
        second.last().unwrap()["text"]
            .as_str()
            .unwrap()
            .starts_with("old14 ")
    );
    assert!(!second[0]["text"].as_str().unwrap().starts_with("old0 "));
}

#[tokio::test]
async fn a_past_conversation_can_be_read_and_another_projects_cannot() {
    let core = Core::boot().await;
    let (_dir, id) = open_project(&core, "Mine").await;
    keep(
        &core,
        &id,
        "c0001",
        vec![
            entry(1, EntryRole::User, "hello"),
            entry(2, EntryRole::Agent, "hi"),
        ],
    );
    keep(
        &core,
        "other-project",
        "c0009",
        vec![entry(1, EntryRole::User, "not yours")],
    );
    let r = core.get("/api/chat/conversations/c0001").await;
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    assert_eq!(j["id"], "c0001");
    assert_eq!(j["title"], "hello");
    assert_eq!(j["entries"].as_array().unwrap().len(), 2);
    assert_eq!(j["entries"][1]["text"], "hi");

    assert_eq!(core.get("/api/chat/conversations/c0009").await.status, 404);
    assert_eq!(core.get("/api/chat/conversations/nope").await.status, 404);
    assert_eq!(
        core.get("/api/chat/conversations/..%2Fother-project%2Fc0009")
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn sources_is_not_a_style_id() {
    let core = Core::boot().await;
    let r = core
        .post(
            "/api/styles",
            json!({"name": "sources", "doc": "# x", "actor": human()}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["id"], "sources-2");
}
