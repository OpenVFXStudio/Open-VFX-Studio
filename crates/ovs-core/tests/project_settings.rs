//! The project's size and frame rate over HTTP (op `setProject`): videos stored on their side, previews made again,
//! undo, and what only an undo may send.
use crate::common::{Core, agent, fixtures, human, transform};
use serde_json::{Value, json};
use std::time::Duration;

async fn project(core: &Core) -> Value {
    core.get("/api/project").await.json()["project"].clone()
}

async fn ops(core: &Core, ops: Value) -> crate::common::Resp {
    core.post("/api/ops", json!({ "actor": human(), "ops": ops }))
        .await
}

/// The asset once its preview says `height` and `fps`.
async fn preview_at(core: &Core, id: &str, height: f64, fps: f64) -> Value {
    let mut last = Value::Null;
    for _ in 0..600 {
        last = project(core).await["assets"][id].clone();
        let of = |k: &str| last["meta"][k].as_f64();
        if of("proxyHeight") == Some(height) && of("proxyFps") == Some(fps) {
            return last;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("no preview at {height} and {fps}: {last}");
}

async fn undo(core: &Core, entry: &Value) -> Value {
    let r = core
        .post("/api/undo", json!({ "entryId": entry, "actor": human() }))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

async fn size_on_disk(core: &Core, proxy: &Value) -> (Option<u32>, Option<f64>) {
    let dir = core.get("/api/project").await.json()["dir"].clone();
    let file = std::path::Path::new(dir.as_str().unwrap()).join(proxy.as_str().unwrap());
    let p = ovs_media::probe(&file).await.unwrap();
    (p.height, p.fps)
}

#[tokio::test(flavor = "multi_thread")]
async fn previews_are_made_again_at_the_new_height_and_rate_and_after_undo() {
    ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    core.with_project().await;
    let r = core
        .post(
            "/api/import",
            json!({ "paths": [fixtures().join("bars-5s.mp4")], "actor": human() }),
        )
        .await
        .json();
    let id = r["assets"][0]["id"].as_str().unwrap().to_string();
    let source = r["assets"][0]["height"].as_f64().unwrap();
    preview_at(&core, &id, source, 30.0).await;
    let half = source / 2.0;
    let r = ops(
        &core,
        json!([{ "op": "setProject", "patch": { "width": 640, "height": half } }]),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let a = preview_at(&core, &id, half, 30.0).await;
    assert_eq!(
        size_on_disk(&core, &a["proxy"]).await,
        (Some(half as u32), Some(30.0))
    );
    let size = r.json()["entryId"].clone();
    let dir = core.get("/api/project").await.json()["dir"].clone();
    let masked = std::path::Path::new(dir.as_str().unwrap()).join("cache/masked");
    std::fs::create_dir_all(&masked).unwrap();
    std::fs::write(masked.join("at-30.webm"), "x").unwrap();
    // The timeline is empty: the rate may change, and the length is counted again.
    let r = ops(
        &core,
        json!([{ "op": "setProject", "patch": { "fps": 24 } }]),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let a = preview_at(&core, &id, half, 24.0).await;
    assert_eq!(a["durationFrames"], 120);
    assert!(!masked.join("at-30.webm").exists());
    assert_eq!(
        size_on_disk(&core, &a["proxy"]).await,
        (Some(half as u32), Some(24.0))
    );
    assert_eq!(
        undo(&core, &r.json()["entryId"]).await["conflicts"],
        json!([])
    );
    assert_eq!(undo(&core, &size).await["conflicts"], json!([]));
    let a = preview_at(&core, &id, source, 30.0).await;
    assert_eq!(a["durationFrames"], 150);
    let p = project(&core).await;
    assert_eq!((&p["width"], &p["fps"]), (&json!(1920), &json!(30)));
}

/// A phone's video is stored 1280x720 and shown 720x1280: in a tall project it covers the frame again.
#[tokio::test(flavor = "multi_thread")]
async fn a_video_stored_on_its_side_goes_by_the_size_it_is_shown_at() {
    let ffmpeg = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let phone = dir.parent().unwrap().join("세로 phone.mp4");
    let out = std::process::Command::new(ffmpeg)
        .args(["-v", "error", "-display_rotation", "90", "-i"])
        .arg(fixtures().join("bars-5s.mp4"))
        .args(["-c", "copy"])
        .arg(&phone)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let r = core
        .post("/api/import", json!({ "paths": [phone], "actor": human() }))
        .await
        .json();
    let a = &r["assets"][0];
    let (w, h) = (a["width"].clone(), a["height"].clone());
    assert!(
        w.as_f64() > h.as_f64(),
        "the asset has the stored size: {a}"
    );
    let seq = project(&core).await["mainSequence"].clone();
    let path = format!("/api/sequence/{}", seq.as_str().unwrap());
    let track = core.get(&path).await.json()["tracks"][0]["id"].clone();
    // Filling the wide frame: a 9:16 picture is fitted 9/16 of 9/16 as wide as the frame.
    let mut t = transform();
    t["scale"] = json!(256.0 / 81.0);
    let clip = json!({ "id": "c1", "type": "clip", "start": 0, "asset": a["id"], "in": 0, "out": 30, "volumeDb": 0, "transform": t });
    let r = ops(
        &core,
        json!([{ "op": "addItem", "sequence": seq, "track": track, "item": clip }]),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let r = ops(
        &core,
        json!([{ "op": "setProject", "patch": { "width": 1080, "height": 1920 } }]),
    )
    .await;
    assert_eq!(r.status, 200, "{}", r.text());
    // The op says it, so the studio comes to the same place.
    assert_eq!(
        r.json()["ops"][0]["pictures"],
        json!({ a["id"].as_str().unwrap(): [h, w] })
    );
    let now = core.get(&path).await.json()["tracks"][0]["items"][0]["transform"]["scale"].clone();
    assert!((now.as_f64().unwrap() - 1.0).abs() < 0.001, "{now}");
}

/// Everything measured on a phone's video goes by the picture as it is shown: a point on it, its preview's height, and
/// its colours without bars beside it.
#[tokio::test(flavor = "multi_thread")]
async fn a_video_stored_on_its_side_is_measured_as_it_is_shown() {
    let ffmpeg = ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)");
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let files = dir.parent().unwrap().to_path_buf();
    let (wide, phone) = (files.join("가로 wide.mp4"), files.join("세로 phone.mp4"));
    // Upright 180x320, bright all over; the phone's is the same picture, stored 320x180 with a turn.
    let picture = "gradients=s=180x320:r=30:d=1:c0=0xa0b0c0:c1=0xf0e8e0:n=2:seed=4:x0=0:y0=0:x1=180:y1=320:speed=0.00001";
    let run = |args: &[&str], out: &std::path::Path| {
        let mut c = std::process::Command::new(&ffmpeg);
        let r = c
            .args(["-v", "error"])
            .args(args)
            .arg(out)
            .output()
            .unwrap();
        assert!(r.status.success(), "{r:?}");
    };
    let coder = ["-c:v", "mpeg4", "-q:v", "2", "-pix_fmt", "yuv420p"];
    let input = ["-f", "lavfi", "-i", picture];
    run(&[&input[..], &coder[..]].concat(), &wide);
    let on_side = files.join("side.mp4");
    let turned = ["-vf", "transpose=clock"];
    run(&[&input[..], &turned[..], &coder[..]].concat(), &on_side);
    let side = on_side.to_string_lossy().into_owned();
    run(
        &["-display_rotation", "90", "-i", &side, "-c", "copy"],
        &phone,
    );
    let shown = ovs_media::probe(&phone).await.unwrap();
    assert!(shown.turned, "{shown:?}");

    let tall = json!([{ "op": "setProject", "patch": { "width": 180, "height": 320 } }]);
    assert_eq!(ops(&core, tall).await.status, 200);
    let r = core
        .post(
            "/api/import",
            json!({ "paths": [phone, wide], "actor": human() }),
        )
        .await
        .json();
    let id = |n: usize| r["assets"][n]["id"].as_str().unwrap().to_string();
    let seq = project(&core).await["mainSequence"].clone();
    let path = format!("/api/sequence/{}", seq.as_str().unwrap());
    let track = core.get(&path).await.json()["tracks"][0]["id"].clone();
    let add = |name: &str, start: i64, asset: String| {
        let clip = json!({ "id": name, "type": "clip", "start": start, "asset": asset, "in": 0, "out": 30, "volumeDb": 0, "transform": transform() });
        json!({ "op": "addItem", "sequence": seq, "track": track, "item": clip })
    };
    let r2 = ops(
        &core,
        json!([add("phone", 0, id(0)), add("wide", 30, id(1))]),
    )
    .await;
    assert_eq!(r2.status, 200, "{}", r2.text());

    // It fills the frame, so a place on the frame is that place of the picture.
    let svc = core.handle().service();
    let f = ovs_core::vfx::find_clip(svc, "phone", None).unwrap();
    assert_eq!(f.src_size, (180.0, 320.0));
    let at = |x: f64, y: f64| {
        let target =
            serde_json::from_value(json!({ "points": [{ "x": x, "y": y, "keep": true }] }));
        let hint = ovs_core::vfx::resolve_target(svc, &f, Some(&target.unwrap()), None).unwrap();
        (hint.points[0].0.round(), hint.points[0].1.round())
    };
    assert_eq!(at(0.5, 0.2), (90.0, 64.0));
    assert_eq!(at(0.25, 0.9), (45.0, 288.0));

    // The preview is as high as the picture shown (it was 180, a third of the picture).
    let a = preview_at(&core, &id(0), 320.0, 30.0).await;
    assert_eq!(size_on_disk(&core, &a["proxy"]).await.0, Some(320));

    // The same picture needs no change to look the same.
    let m = core
        .post(
            "/api/colour/match",
            json!({ "item": "phone", "to": "wide" }),
        )
        .await;
    assert_eq!(m.status, 200, "{}", m.text());
    for (k, v) in m.json()["color"].as_object().unwrap() {
        assert!(v.as_f64().unwrap_or(0.0).abs() < 0.03, "{k}: {}", m.text());
    }
}

#[tokio::test]
async fn a_rate_with_clips_and_what_only_an_undo_sends_are_refused() {
    let core = Core::boot().await;
    core.with_project().await;
    for (op, status) in [
        (
            json!({ "op": "setProject", "patch": { "width": 1080 }, "asIs": true }),
            400,
        ),
        (
            json!({ "op": "setProject", "patch": { "fps": 24 }, "durations": {} }),
            400,
        ),
        (json!({ "op": "setProject", "patch": { "width": 8 } }), 409),
    ] {
        let r = ops(&core, json!([op])).await;
        assert_eq!(r.status, status, "{}", r.text());
    }
    let seq = project(&core).await["mainSequence"].clone();
    let marker = json!({ "id": "m", "at": 1, "label": "a", "kind": "marker" });
    ops(
        &core,
        json!([{ "op": "addMarker", "sequence": seq, "marker": marker }]),
    )
    .await;
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": agent(), "ops": [{ "op": "setProject", "patch": { "fps": 24 } }] }),
        )
        .await;
    assert_eq!(r.status, 409);
    assert!(
        r.text().contains("while the timeline is empty"),
        "{}",
        r.text()
    );
}
