//! POST /api/presets/channels: a preset's settings in, its keys out.
use serde_json::json;

use crate::common::*;

#[tokio::test(flavor = "multi_thread")]
async fn channels_route_answers_and_refuses() {
    let core = Core::boot().await;
    let ok = core
        .post(
            "/api/presets/channels",
            json!({"effect": "flash", "fps": 30,
                   "settings": {"at": 10, "length": 9, "strength": 1}}),
        )
        .await;
    assert_eq!(ok.status, 200, "{}", ok.text());
    let wash = ok.json()["channels"]["wash"].clone();
    assert_eq!(wash[0], json!({"f": 9, "v": 0, "ease": "hold"}));
    assert_eq!(wash[1], json!({"f": 10, "v": 1, "ease": "out"}));
    assert_eq!(wash[2], json!({"f": 19, "v": 0}));

    let bad = core
        .post(
            "/api/presets/channels",
            json!({"effect": "flash", "fps": 30,
                   "settings": {"at": 10, "length": 9, "strength": 3}}),
        )
        .await;
    assert_eq!(bad.status, 400, "{}", bad.text());
    assert_eq!(bad.json()["error"]["code"], "Invalid");
    assert!(
        bad.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("flash")
    );

    let unknown = core
        .post(
            "/api/presets/channels",
            json!({"effect": "wobble", "fps": 30,
                   "settings": {"at": 0, "length": 9, "strength": 1}}),
        )
        .await;
    assert_eq!(unknown.status, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_must_be_an_object() {
    let core = Core::boot().await;
    for body in [
        json!({"effect": "flash", "fps": 30}),
        json!({"effect": "flash", "fps": 30, "settings": 5}),
        json!({"effect": "flash", "fps": 30, "settings": null}),
    ] {
        let r = core.post("/api/presets/channels", body).await;
        assert_eq!(r.status, 400, "{}", r.text());
        assert_eq!(r.json()["error"]["message"], "settings must be an object.");
    }
}
