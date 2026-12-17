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
        json!({"effect": "flash", "fps": 30, "settings": 5}),
        json!({"effect": "flash", "fps": 30, "settings": null}),
    ] {
        let r = core.post("/api/presets/channels", body).await;
        assert_eq!(r.status, 400, "{}", r.text());
        assert_eq!(r.json()["error"]["message"], "settings must be an object.");
    }
    // No settings and no key frame to start the defaults at.
    let r = core
        .post(
            "/api/presets/channels",
            json!({"effect": "flash", "fps": 30}),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text());
    assert_eq!(
        r.json()["error"]["message"],
        "Give settings, or at (a key frame) to start from the defaults."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_settings_starts_from_the_defaults_at_the_given_frame() {
    let core = Core::boot().await;
    let r = core
        .post(
            "/api/presets/channels",
            json!({"effect": "shake", "fps": 30, "at": 80}),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    // default_settings(Shake, 80, 30): 0.5 s is 15 frames.
    assert_eq!(
        r.json()["settings"],
        json!({"at": 80, "length": 15, "strength": 20, "speed": 12, "seed": 1})
    );
    let x = r.json()["channels"]["x"].as_array().cloned().unwrap();
    assert_eq!(x.first().unwrap()["f"], 80);
    assert_eq!(x.last().unwrap()["f"], 95);

    let flash = core
        .post(
            "/api/presets/channels",
            json!({"effect": "flash", "fps": 30, "at": 30}),
        )
        .await;
    assert_eq!(
        flash.json()["settings"],
        json!({"at": 30, "length": 9, "strength": 1, "color": "#ffffff"})
    );
    // Given settings come back as they were sent.
    let given = core
        .post(
            "/api/presets/channels",
            json!({"effect": "pushIn", "fps": 30,
                   "settings": {"at": 5, "length": 60, "strength": 0.3}}),
        )
        .await;
    assert_eq!(
        given.json()["settings"],
        json!({"at": 5, "length": 60, "strength": 0.3})
    );
}
