//! A steadied clip in a real render: a clip shaken by known amounts stands still, over a split too. Needs ffmpeg
//! (OVS_FFMPEG).
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;

use ovs_media::track::{picture_moves, steady};
use ovs_project::{CreateProjectOpts, Item, State, Steady, create_project};
use ovs_render::effects::{steady_kept, steady_moves};
use ovs_render::scene::CancellationToken;
use ovs_render::{TimelineRenderReq, render_timeline};
use tokio::sync::mpsc;

use crate::common;
use crate::render_timeline::small;

const FPS: f64 = 30.0;

/// 100 frames of 320x180 cut out of a larger still pattern, up to 6 pixels off its middle, another place each frame.
async fn shaky(out: &Path) {
    let mut a: Vec<OsString> = [
        "-y",
        "-hide_banner",
        "-v",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=400x260:r=30:d=0.03,loop=-1:1,setpts=N/30/TB,crop=320:180:x='40-round(6*sin(n*1.3))':y='40-round(4*cos(n*2.1))':exact=1",
        "-frames:v",
        "100",
        "-pix_fmt",
        "gray",
        "-c:v",
        "ffv1",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    a.push(out.as_os_str().to_owned());
    ovs_media::run(&ovs_media::ffmpeg_path().unwrap(), &a, Default::default())
        .await
        .unwrap();
}

/// The largest step between two frames that follow each other, in pixels of a 320 wide picture.
async fn largest_step(file: &Path, frames: (i64, i64)) -> f64 {
    let moves = picture_moves(file, frames, FPS, &CancellationToken::new(), None)
        .await
        .unwrap();
    assert_eq!(moves.len() as i64, frames.1 - frames.0);
    assert!(moves.iter().all(|m| m.sure > 0.5), "{moves:?}");
    moves
        .iter()
        .map(|m| m.motion.x.hypot(m.motion.y) * 320.0)
        .fold(0.0, f64::max)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shaken_clip_stands_still_once_it_is_steadied() {
    let tmp = std::env::temp_dir()
        .join(format!("ovs-steady-{}", std::process::id()))
        .join("흔들림 project");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let src = tmp.join("shaky.mkv");
    shaky(&src).await;
    let none = CancellationToken::new();
    let shown = (45, 65);
    assert!(!steady_kept(&tmp, &src, shown, FPS));
    let moves = steady_moves(&tmp, &src, shown, FPS, &none, None)
        .await
        .unwrap();
    assert!(steady_kept(&tmp, &src, shown, FPS));
    let zoom = steady::zoom_over(&moves, shown.0..shown.1, 1.0, 9.0 / 16.0, FPS);
    assert!(zoom > 1.03 && zoom < 1.08, "{zoom}");

    // The clip in two halves, as a split leaves them.
    let (project, mut seq) = create_project(
        "t",
        CreateProjectOpts {
            fps: Some(FPS),
            width: Some(320),
            height: Some(180),
        },
    );
    let mut project = project;
    let mut asset = common::asset("v", "shaky.mkv", ovs_project::AssetKind::Video, false, None);
    (asset.duration_frames, asset.width, asset.height) = (100, Some(320.0), Some(180.0));
    project.assets.insert("v".into(), asset);
    let half = |id: &str, start: i64, (a, b): (i64, i64)| {
        let Item::Clip(mut c) = common::clip(id, start, 1, "v") else {
            unreachable!()
        };
        (c.r#in, c.out) = (a, b);
        c.steady = Some(Steady { amount: 1.0, zoom });
        Item::Clip(c)
    };
    seq.tracks[0].items = vec![half("a", 0, (45, 54)), half("b", 9, (54, 65))];
    let seq_id = seq.id.clone();
    let state = State::new(project, vec![seq]);
    let out = tmp.join("steady.mp4");
    let (tx, rx) = mpsc::channel(4096);
    drop(rx);
    render_timeline(TimelineRenderReq {
        project_dir: tmp.clone(),
        state: Arc::new(state),
        seq_id,
        preset: small(),
        out_file: out.clone(),
        chunk_sec: Some(60.0),
        cancel: none,
        progress: tx,
        runtime_js: ovs_render::scene::scene_runtime_path(),
        range: None,
    })
    .await
    .unwrap();
    let was = largest_step(&src, (46, 65)).await;
    let is = largest_step(&out, (1, 20)).await;
    assert!(was > 8.0, "{was}");
    assert!(is < 0.5, "{is} of {was}");
    let _ = std::fs::remove_dir_all(tmp.parent().unwrap());
}
