//! The sound tools: the mixer.
use crate::timeline::{World, agent, cut, ok, refused};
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
async fn set_sound_sets_how_clips_sound() {
    let (w, s) = (cut(), agent());
    let sound = |w: &World, track: usize| -> Vec<Value> {
        (w.seq()["tracks"][track]["items"].as_array().unwrap().iter())
            .map(|i| i.get("sound").cloned().unwrap_or(Value::Null))
            .collect()
    };
    let first = w.seq()["tracks"][0]["items"][0]["id"].clone();
    ok(
        &s,
        &w,
        "set_sound",
        json!({"items": [first], "pan": -0.5, "low": 3}),
    )
    .await;
    assert_eq!(sound(&w, 0)[0], json!({"pan": -0.5, "low": 3}));
    assert_eq!(sound(&w, 0)[1], Value::Null);
    // Only what is given changes; 0 takes a setting off.
    ok(
        &s,
        &w,
        "set_sound",
        json!({"track": "V1", "low": 0, "denoise": 0.5}),
    )
    .await;
    let all = sound(&w, 0);
    assert_eq!(all[0], json!({"pan": -0.5, "denoise": 0.5}));
    assert!(
        all[1..].iter().all(|v| *v == json!({"denoise": 0.5})),
        "{all:?}"
    );
    for bad in [
        json!({"track": "V1"}),
        json!({"low": 3}),
        json!({"track": "V1", "items": ["a"], "low": 3}),
        json!({"track": "V1", "low": 20}),
        json!({"track": "V1", "even": 1.5}),
        json!({"items": [], "low": 3}),
        json!({"track": "V9", "low": 3}),
        json!({"track": "V1", "bass": 3}),
    ] {
        refused(&s, &w, "set_sound", bad).await;
    }
}

#[tokio::test]
async fn set_ducking_lets_a_track_step_back_under_others() {
    let (w, s) = (cut(), agent());
    let duck = |w: &World| w.seq()["tracks"][1].get("duck").cloned();
    ok(&s, &w, "set_ducking", json!({"track": "A1"})).await;
    assert_eq!(duck(&w), Some(json!({"by": 12, "fade": 0.5})));
    let v1 = w.seq()["tracks"][0]["id"].clone();
    ok(
        &s,
        &w,
        "set_ducking",
        json!({"track": "A1", "by": 18, "under": ["V1"]}),
    )
    .await;
    // What is not given stays.
    ok(&s, &w, "set_ducking", json!({"track": "A1", "fade": 1})).await;
    assert_eq!(duck(&w), Some(json!({"by": 18, "fade": 1, "under": [v1]})));
    for bad in [
        json!({"track": "A9"}),
        json!({"track": "A1", "by": 50}),
        json!({"track": "A1", "under": []}),
        json!({"track": "A1", "under": ["A1"]}),
        json!({"track": "A1", "under": ["A9"]}),
        json!({"track": "A1", "off": true, "by": 3}),
        json!({"track": "A1", "depth": 3}),
    ] {
        refused(&s, &w, "set_ducking", bad).await;
    }
    ok(&s, &w, "set_ducking", json!({"track": "A1", "off": true})).await;
    assert_eq!(duck(&w), None);
}

#[tokio::test]
async fn mark_beats_marks_them_and_tells_where_they_are() {
    let (w, s) = (cut(), agent());
    let marked = |w: &World| w.seq()["tracks"][1]["items"][0].get("beats").cloned();
    let r = ok(&s, &w, "mark_beats", json!({"item": "s"})).await;
    assert_eq!((&r["bpm"], &r["beats"]), (&json!(120), &json!([15, 30])));
    assert_eq!(r["beatsSec"], json!([0.5, 1.0]));
    assert_eq!(marked(&w), Some(json!(true)));
    ok(&s, &w, "mark_beats", json!({"item": "s", "off": true})).await;
    assert_eq!(marked(&w), None);
    // A sound without a beat is not marked.
    let t = refused(&s, &w, "mark_beats", json!({"item": "a"})).await;
    assert!(t.contains("no steady beat"), "{t}");
    assert_eq!(w.seq()["tracks"][0]["items"][0].get("beats"), None);
    refused(&s, &w, "mark_beats", json!({})).await;
}

#[tokio::test]
async fn loudness_is_measured_and_set() {
    let (w, s) = (cut(), agent());
    let r = ok(&s, &w, "measure_loudness", json!({})).await;
    assert_eq!((&r["lufs"], &r["target"]), (&json!(-20.5), &json!(-14)));
    ok(&s, &w, "set_loudness", json!({"lufs": -16})).await;
    assert_eq!(w.settings(), json!({"loudnessLufs": -16}));
    ok(&s, &w, "set_loudness", json!({"asMixed": true})).await;
    assert_eq!(w.settings(), json!({"loudnessLufs": -14, "asMixed": true}));
    for bad in [
        json!({}),
        json!({"lufs": -3}),
        json!({"lufs": -14, "asMixed": true}),
    ] {
        refused(&s, &w, "set_loudness", bad).await;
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

#[tokio::test]
async fn remove_noise_asks_for_a_job_for_clips_or_a_track() {
    let (w, s) = (cut(), agent());
    let sent = |w: &World| -> Value {
        let all = w.sent.lock().unwrap();
        let (_, body) = all.iter().rev().find(|(p, _)| p == "/api/noise").unwrap();
        body.clone().unwrap()
    };
    let r = ok(
        &s,
        &w,
        "remove_noise",
        json!({"track": "V1", "amount": 0.8}),
    )
    .await;
    assert_eq!(
        (&r["id"], &r["kind"]),
        (&json!("j1"), &json!("clean-sound"))
    );
    let b = sent(&w);
    let on_track = w.seq()["tracks"][0]["items"].as_array().unwrap().len();
    assert_eq!(b["items"].as_array().unwrap().len(), on_track);
    assert_eq!(
        (&b["amount"], &b["oneVoice"], &b["sequence"]),
        (&json!(0.8), &json!(false), &json!("s1"))
    );
    assert_eq!(b["actor"]["kind"], "agent");
    // Without a model the agent reads what to do, as a refusal of its own and not as a failure of OVS.
    let first = w.seq()["tracks"][0]["items"][0]["id"].clone();
    let said = refused(
        &s,
        &w,
        "remove_noise",
        json!({"items": [first], "keep": "main voice"}),
    )
    .await;
    assert!(said.contains("clean-sound"), "{said}");
    for bad in [
        json!({}),
        json!({"track": "V1", "amount": 0}),
        json!({"track": "V1", "keep": "nobody"}),
        json!({"track": "V1", "strength": 1}),
    ] {
        refused(&s, &w, "remove_noise", bad).await;
    }
}
