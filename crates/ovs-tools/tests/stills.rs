//! Save frame and Freeze frame as tools: what the core is asked, in frames.
use crate::subtitles::asked;
use crate::timeline::{agent, cut, ok, refused};
use serde_json::json;

#[tokio::test]
async fn save_frame_answers_with_the_picture() {
    let (w, s) = (cut(), agent());
    let r = ok(&s, &w, "save_frame", json!({"atSec": 1.5})).await;
    assert_eq!(r["asset"], "a9");
    assert_eq!(
        asked(&w, "/api/frames/save"),
        json!({"sequence": "s1", "at": 45})
    );
    let a = json!({"atSec": 1, "item": "x"});
    assert!(refused(&s, &w, "save_frame", a).await.contains("item"));
}

#[tokio::test]
async fn split_item_holds_the_picture_at_the_cut() {
    let (w, s) = (cut(), agent());
    let id = "a";
    let a = json!({"item": id, "atSec": 1, "holdSec": 1.5});
    let r = ok(&s, &w, "split_item", a).await;
    assert_eq!(r["created"], json!(["i9", "i8"]));
    assert_eq!(
        (&r["asset"], &r["item"], &r["right"]),
        (&json!("a9"), &json!("i9"), &json!("i8"))
    );
    let sent = asked(&w, "/api/frames/hold");
    assert_eq!(
        (&sent["item"], &sent["at"], &sent["frames"]),
        (&json!(id), &json!(30), &json!(45))
    );
    assert!(sent["expect"].is_number(), "{sent}");
    assert!(w.edits().is_empty(), "one edit, the core's");
}
