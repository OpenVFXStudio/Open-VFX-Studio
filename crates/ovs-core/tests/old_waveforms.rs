//! Waveforms of an older OVS: that of a sound that starts later than its picture had it too early and is made again when
//! the project opens; the others stay as they are.
use crate::common::{Core, fixtures, human};
use serde_json::{Value, json};

#[tokio::test(flavor = "multi_thread")]
async fn only_the_waveform_of_a_late_sound_is_made_again() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    std::fs::create_dir_all(dir.join("cache/waveforms")).unwrap();
    std::fs::create_dir_all(dir.join("media")).unwrap();
    std::fs::copy(fixtures().join("bars-5s.mp4"), dir.join("media/on.mp4")).unwrap();
    let ok = std::process::Command::new(ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)"))
        .args([
            "-y",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=gray:s=32x32:r=30:d=2",
            "-itsoffset",
            "0.8",
            "-i",
        ])
        .arg(fixtures().join("tone-3s.wav"))
        .args([
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-c:v",
            "ffv1",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(dir.join("media/late.mkv"))
        .status()
        .unwrap();
    assert!(ok.success());
    let old = r#"{"rate":100,"peaks":[0.5,0.5]}"#;
    let add = |id: &str, path: &str| {
        std::fs::write(dir.join(format!("cache/waveforms/{id}.json")), old).unwrap();
        json!({ "op": "addAsset", "asset": { "id": id, "path": path, "kind": "audio", "durationFrames": 60, "srcFps": null,
            "width": null, "height": null, "hasAudio": true, "vfr": false, "proxy": null,
            "meta": { "waveform": format!("cache/waveforms/{id}.json") } } })
    };
    // One the project's file names beside the project is not the project's to change.
    let beside = dir.with_file_name("beside.json");
    std::fs::write(&beside, old).unwrap();
    let mut other = add("a", "media/late.mkv");
    other["asset"]["meta"]["waveform"] = json!("../beside.json");
    let ops = [
        other,
        add("on", "media/on.mp4"),
        add("late", "media/late.mkv"),
    ];
    let r = core
        .post("/api/ops", json!({ "actor": human(), "ops": ops }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let mut ws = core.events().await;
    let r = core.post("/api/project/open", json!({ "dir": dir })).await;
    assert_eq!(r.status, 200, "{}", r.text());
    let mut assets = Value::Null;
    for _ in 0..100 {
        assets = core.get("/api/project").await.json()["project"]["assets"].clone();
        if assets["late"]["meta"]["waveform"] != "cache/waveforms/late.json" {
            break;
        }
        ws.wait_for(|v| v["type"] == "ops").await;
    }
    assert_eq!(assets["a"]["meta"]["waveform"], "../beside.json");
    assert!(!dir.with_file_name("beside-2.json").exists());
    assert_eq!(
        assets["late"]["meta"]["waveform"],
        "cache/waveforms/late-2.json"
    );
    let read = |f: &str| std::fs::read_to_string(dir.join("cache/waveforms").join(f)).unwrap();
    let new: Value = serde_json::from_str(&read("late-2.json")).unwrap();
    let first = (new["peaks"].as_array().unwrap().iter()).position(|p| p.as_f64().unwrap() > 0.05);
    assert_eq!(first, Some(80));
    assert_eq!(assets["on"]["meta"]["waveform"], "cache/waveforms/on.json");
    assert_eq!(read("on.json"), r#"{"rate":100,"v":2,"peaks":[0.5,0.5]}"#);
}
