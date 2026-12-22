//! The sound tools: the mixer.
use crate::timeline::{agent, cut, ok, refused};
use serde_json::{Value, json};

#[tokio::test]
async fn set_track_moves_the_faders_of_a_track() {
    let (w, s) = (cut(), agent());
    ok(
        &s,
        &w,
        "set_track",
        json!({"track": "A1", "volumeDb": -6, "pan": -0.5}),
    )
    .await;
    let t = &w.seq()["tracks"][1];
    assert_eq!((&t["volumeDb"], &t["pan"]), (&json!(-6), &json!(-0.5)));
    // A video track has them too: its clips' own sound.
    ok(&s, &w, "set_track", json!({"track": "V1", "volumeDb": -3})).await;
    assert_eq!(w.seq()["tracks"][0]["volumeDb"], json!(-3));
    // Back where they were is a track without them.
    ok(
        &s,
        &w,
        "set_track",
        json!({"track": "A1", "volumeDb": 0, "pan": 0}),
    )
    .await;
    let t = &w.seq()["tracks"][1];
    assert_eq!((t.get("volumeDb"), t.get("pan")), (None, None));
    for bad in [
        json!({"track": "A1", "volumeDb": 40}),
        json!({"track": "A1", "pan": 2}),
    ] {
        refused(&s, &w, "set_track", bad).await;
    }
}

#[tokio::test]
async fn set_master_sets_the_level_of_everything() {
    let (w, s) = (cut(), agent());
    ok(&s, &w, "set_master", json!({"volumeDb": -4.5})).await;
    assert_eq!(w.seq()["masterDb"], json!(-4.5));
    ok(&s, &w, "set_master", json!({"volumeDb": 0})).await;
    assert_eq!(w.seq().get("masterDb"), None::<&Value>);
    refused(&s, &w, "set_master", json!({"volumeDb": 13})).await;
    refused(&s, &w, "set_master", json!({"db": 3})).await;
}
