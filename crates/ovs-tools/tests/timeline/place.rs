//! `add_clip`: the part the user marked, a picture without its sound, and room among what lies there.
use serde_json::{Value, json};

use super::{World, agent, cut, has, ok, refused};

fn mark(w: &World, marks: Value) {
    w.user(json!([{ "op": "setAsset", "asset": "v", "patch": { "marks": marks } }]));
}

/// The timeline with the new ids as `new`, `half1`, ….
fn picture(w: &World, r: &Value) -> Vec<String> {
    let made = r["created"].as_array().expect("created");
    let name = |i: usize| match i {
        0 => "new".to_string(),
        i => format!("half{i}"),
    };
    let named = |line: String| {
        let ids = made.iter().enumerate();
        ids.fold(line, |l, (i, id)| {
            l.replace(id.as_str().unwrap(), &name(i))
        })
    };
    w.picture().into_iter().map(named).collect()
}

fn item(w: &World, id: &Value) -> Value {
    let seq = w.seq();
    let mut items = seq["tracks"].as_array().unwrap().iter();
    items
        .find_map(|t| {
            let mut of = t["items"].as_array().unwrap().iter();
            of.find(|i| i["id"] == *id).cloned()
        })
        .expect("the item")
}

#[tokio::test]
async fn add_clip_takes_the_marked_part_and_says_so() {
    let (w, s) = (cut(), agent());
    mark(&w, json!({"in": 2, "out": 3.5}));
    let list = ok(&s, &w, "list_assets", json!({})).await;
    let v = list.as_array().unwrap().iter().find(|a| a["id"] == "v");
    assert_eq!(v.unwrap()["marks"], json!({"in": 2, "out": 3.5}));

    let a = json!({"asset": "v", "track": "V1", "startSec": 10});
    let r = ok(&s, &w, "add_clip", a).await;
    let it = item(&w, &r["created"][0]);
    assert_eq!((&it["in"], &it["out"]), (&json!(60), &json!(105)));
    assert_eq!(r["part"], json!({"inSec": 2.0, "outSec": 3.5}));
    has(&r["note"], &["the user marked", "inSec"]);

    // Asked for otherwise: that, and not a word about the marks.
    let a = json!({"asset": "v", "track": "V1", "startSec": 20, "inSec": 1, "outSec": 2});
    let r = ok(&s, &w, "add_clip", a).await;
    let it = item(&w, &r["created"][0]);
    assert_eq!((&it["in"], &it["out"]), (&json!(30), &json!(60)));
    assert!(r.get("part").is_none() && r.get("note").is_none(), "{r}");
}

/// A file put in a clip's place starts where the marked part does, too.
#[tokio::test]
async fn replace_clip_starts_at_the_marks() {
    let (w, s) = (cut(), agent());
    w.user(json!([{ "op": "setAsset", "asset": "mute", "patch": { "marks": {"in": 4, "out": 5} } }]));
    let r = ok(
        &s,
        &w,
        "replace_clip",
        json!({"item": "a", "asset": "mute"}),
    )
    .await;
    assert_eq!(r["fromSec"], json!(4.0));
    assert_eq!(item(&w, &json!("a"))["in"], json!(120));
}

#[tokio::test]
async fn sound_false_is_the_picture_alone() {
    let (w, s) = (cut(), agent());
    let a = json!({"asset": "v", "track": "V1", "startSec": 10, "outSec": 1, "sound": false});
    let r = ok(&s, &w, "add_clip", a).await;
    assert_eq!(item(&w, &r["created"][0])["audio"], false);
}

#[tokio::test]
async fn insert_pushes_what_follows_and_splits_what_plays_there() {
    let (w, s) = (cut(), agent());
    let a = json!({"asset": "v", "track": "V1", "startSec": 1.5, "outSec": 1, "mode": "insert"});
    let r = ok(&s, &w, "add_clip", a).await;
    assert_eq!(
        picture(&w, &r),
        [
            "Picture: a@0+30 b@30+15 new@45+30 half1@75+15 c@90+30",
            "Voice: s@30+15 half2@75+15",
            "Captions: k@90+30",
            "Titles: t@90+15",
            "Music: x@0+50 y@50+70",
        ]
    );
    assert_eq!(r["moved"]["markers"], 1);
    assert_eq!(r["track"]["tag"], "V1");
    has(&r["note"], &["Music (A2)", "locked"]);
    assert_eq!(w.edits().len(), 1, "one edit, one undo");
}

#[tokio::test]
async fn overwrite_takes_the_place_of_what_is_there_and_moves_nothing() {
    let (w, s) = (cut(), agent());
    let a = json!({"asset": "v", "track": "V1", "startSec": 1.5, "outSec": 1, "mode": "overwrite"});
    let r = ok(&s, &w, "add_clip", a).await;
    assert_eq!(
        picture(&w, &r),
        [
            "Picture: a@0+30 b@30+15 new@45+30 half1@75+15",
            "Voice: s@30+15",
            "Captions: k@60+30",
            "Titles: t@60+15",
            "Music: x@0+50 y@50+70",
        ]
    );
    assert_eq!(r["deleted"], json!(["c"]));
    assert_eq!(r["created"].as_array().unwrap().len(), 2, "{r}");
    assert_eq!(w.edits().len(), 1, "one edit, one undo");
}

#[tokio::test]
async fn a_place_among_others_is_refused_with_the_reason() {
    let (w, s) = (cut(), agent());
    let on = |track: &str, mode: &str| json!({"asset": "v", "track": track, "startSec": 1, "outSec": 1, "mode": mode});
    let t = refused(&s, &w, "add_clip", on("A2", "insert")).await;
    assert!(
        t.contains("Music (A2) is locked") && t.contains("ask them"),
        "{t}"
    );
    let t = refused(&s, &w, "add_clip", on("C1", "overwrite")).await;
    assert!(t.contains("Captions (C1)"), "{t}");
    let t = refused(&s, &w, "add_clip", on("V9", "insert")).await;
    assert!(t.contains("NotFound: track V9"), "{t}");
}

/// What the user changed since the agent looked is not cut away.
#[tokio::test]
async fn overwriting_what_the_user_just_changed_is_refused() {
    let (w, s) = (cut(), agent());
    ok(&s, &w, "get_timeline", json!({})).await;
    w.user(json!([{ "op": "setItem", "sequence": "s1", "item": "c", "patch": {"volumeDb": -6} }]));
    let a = json!({"asset": "v", "track": "V1", "startSec": 2, "outSec": 1, "mode": "overwrite"});
    let t = refused(&s, &w, "add_clip", a).await;
    assert!(t.contains("The user changed c"), "{t}");
}
