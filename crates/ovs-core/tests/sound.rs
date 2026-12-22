//! The sound part of the core: what the preview asks about a file's sound.
use crate::common::*;
use crate::media_ffmpeg::korean_project;

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// A sound made by ffmpeg's `aevalsrc` (`exprs`: one per channel, `|` between).
pub(crate) fn sound_file(dir: &Path, name: &str, exprs: &str, sec: f64) -> PathBuf {
    let p = dir.join(name);
    let st = std::process::Command::new(ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)"))
        .args(["-y", "-hide_banner", "-loglevel", "error", "-f", "lavfi"])
        .arg("-i")
        .arg(format!("aevalsrc='{exprs}':s=48000:d={sec}"))
        .args(["-c:a", "pcm_s16le"])
        .arg(&p)
        .status()
        .unwrap();
    assert!(st.success());
    p
}

#[tokio::test(flavor = "multi_thread")]
async fn says_where_a_track_steps_back() {
    let core = Core::boot().await;
    let (dir, seq, _) = korean_project(&core, "DU", json!({})).await;
    let word = sound_file(&dir, "말 voice.wav", "0.2*sin(2*PI*440*t)", 1.0);
    let bed = sound_file(&dir, "bed.wav", "0.2*sin(2*PI*300*t)", 6.0);
    let got = core
        .post("/api/import", json!({ "paths": [word, bed] }))
        .await
        .json();
    let id = |i: usize| got["assets"][i]["id"].clone();
    let clip = |id: &str, asset: Value, start: i64, out: i64| {
        json!({"id": id, "type": "clip", "start": start, "version": 1, "asset": asset, "in": 0, "out": out, "volumeDb": 0,
            "transform": {"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1}})
    };
    let ops = json!([
        {"op": "addTrack", "sequence": seq, "track": {"id": "mu", "kind": "audio", "name": "Music", "muted": false, "items": []}},
        {"op": "addTrack", "sequence": seq, "track": {"id": "vo", "kind": "audio", "name": "Voice", "muted": false, "items": []}},
        {"op": "addItem", "sequence": seq, "track": "mu", "item": clip("b", id(1), 0, 180)},
        {"op": "addItem", "sequence": seq, "track": "vo", "item": clip("w", id(0), 60, 30)},
        {"op": "setTrack", "sequence": seq, "track": "mu", "patch": {"duck": {"by": 10, "fade": 0.4}}},
    ]);
    let r = core
        .post("/api/ops", json!({"actor": {"kind": "human", "name": "t"}, "clientBatchId": "b1", "ops": ops}))
        .await;
    assert_eq!(r.status, 200, "{}", r.json());
    let at = core
        .get(&format!("/api/audio/ducking?sequence={seq}"))
        .await
        .json();
    // Words from 2.0 to 3.0 s, 0.05 s of room, 0.4 s down and up.
    assert_eq!(
        at[&seq]["mu"],
        json!([[46.5, 0.0], [58.5, -10.0], [91.5, -10.0], [103.5, 0.0]])
    );
    assert_eq!(
        core.get("/api/audio/ducking?sequence=nope").await.status,
        404
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn says_how_many_channels_a_sound_has() {
    let core = Core::boot().await;
    let (dir, _, _) = korean_project(&core, "CH", json!({})).await;
    let one = sound_file(&dir, "one voice.wav", "0.1*sin(2*PI*440*t)", 1.0);
    let two = sound_file(
        &dir,
        "두 채널.wav",
        "0.1*sin(2*PI*440*t)|0.1*sin(2*PI*550*t)",
        1.0,
    );
    let got = core
        .post("/api/import", json!({ "paths": [one, two] }))
        .await
        .json();
    let ids: Vec<&str> = got["assets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    let ask = async |id: &str| -> Value {
        core.get(&format!("/api/audio/channels?asset={id}"))
            .await
            .json()
    };
    assert_eq!(ask(ids[0]).await, json!({ "channels": 1 }));
    assert_eq!(ask(ids[1]).await, json!({ "channels": 2 }));
    assert_eq!(core.get("/api/audio/channels?asset=nope").await.status, 404);
    assert_eq!(core.get("/api/audio/channels").await.status, 400);
}
