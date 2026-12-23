//! `list_assets(said)` against a fake core: what it asks, and what an agent reads.
use serde_json::{Value, json};

use crate::recording::{Script, args, session, text_of};

fn hit(asset: &str, at: f64) -> Value {
    json!({
        "asset": asset, "name": format!("{asset}.mp4"), "startSec": at, "endSec": at + 0.5,
        "before": "Now ", "found": "open the door", "after": ".", "inSec": at - 0.5, "outSec": at + 1.0,
    })
}

fn core() -> Script {
    let core = Script::default();
    core.on(
        "GET /api/project",
        vec![Ok(json!({
            "project": {"fps": 30, "mainSequence": "s", "bins": [{"id": "b1", "name": "Day 2", "assets": ["b", "c"]}],
                "assets": {"a": {"id": "a", "path": "media/a.mp4"}, "b": {"id": "b", "path": "media/b.mp4"},
                    "c": {"id": "c", "path": "D:\\shots\\c 1.mp4"}}},
            "sequences": []
        }))],
    );
    core.on(
        "GET /api/media/said?q=open%20the%20door&limit=500",
        vec![Ok(
            json!({"found": [hit("a", 3.0), hit("b", 7.0)], "total": 2, "withoutWords": ["c"]}),
        )],
    );
    core
}

async fn ask(core: &Script, a: Value) -> (bool, String) {
    let r = session().call(core, "list_assets", args(a)).await;
    (r.is_error == Some(true), text_of(&r))
}

#[tokio::test]
async fn says_where_the_words_are_and_which_files_nobody_heard() {
    let core = core();
    let (bad, text) = ask(&core, json!({"said": "open the door"})).await;
    assert!(!bad, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        v["found"][0],
        json!({"asset": "a", "name": "a.mp4", "atSec": 3.0, "text": "Now open the door.", "inSec": 2.5, "outSec": 4.0})
    );
    assert_eq!(v["total"], 2);
    assert_eq!(v["withoutWords"], json!([{"id": "c", "name": "c 1.mp4"}]));
    assert!(v["note"].as_str().unwrap().contains("wordsOf"), "{v}");
}

#[tokio::test]
async fn goes_with_a_folder_and_not_with_show() {
    let core = core();
    let (_, text) = ask(&core, json!({"said": "open the door", "folder": "day 2"})).await;
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        (&v["found"][0]["asset"], &v["total"]),
        (&json!("b"), &json!(1))
    );
    let (bad, text) = ask(&core, json!({"said": "x", "folder": "nope"})).await;
    assert!(bad && text.contains("Day 2"), "{text}");
    let (bad, text) = ask(&core, json!({"said": "x", "show": "unused"})).await;
    assert!(bad && text.contains("show"), "{text}");
}
