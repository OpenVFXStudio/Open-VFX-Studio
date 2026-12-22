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
