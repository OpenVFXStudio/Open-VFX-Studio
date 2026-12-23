//! A steadied clip in a real render: a clip shaken by known amounts stands still, over a split too. Needs ffmpeg
//! (OVS_FFMPEG).
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;

use ovs_media::track::{picture_moves, steady};
use ovs_project::{CreateProjectOpts, Item, Keyed, State, Steady, create_project};
use ovs_render::effects::{SteadiedProxy, steadied_proxy, steady_kept, steady_moves};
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

/// How much neighbouring pixels of a file's first picture differ, on average.
async fn detail(file: &Path) -> f64 {
    let raw = file.with_extension("detail");
    let mut a: Vec<OsString> = ["-y", "-v", "error", "-i"].map(OsString::from).into();
    a.push(file.into());
    a.extend(["-frames:v", "1", "-vf", "extractplanes=y", "-f", "rawvideo"].map(OsString::from));
    a.push(raw.clone().into());
    ovs_media::run(&ovs_media::ffmpeg_path().unwrap(), &a, Default::default())
        .await
        .unwrap();
    let y = std::fs::read(raw).unwrap();
    let sum: u64 = y.windows(2).map(|p| u64::from(p[0].abs_diff(p[1]))).sum();
    sum as f64 / y.len() as f64
}

/// An export larger than the project shows a steadied clip as sharp as any other clip of its file.
#[tokio::test(flavor = "multi_thread")]
async fn a_steadied_clip_keeps_its_detail_in_a_larger_export() {
    let tmp = std::env::temp_dir().join(format!("ovs-steady-large-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let src = tmp.join("fine.mkv");
    let fine = "color=gray:s=640x360:r=30:d=0.5,format=gray,geq=lum='128+80*sin(X*2)*cos(Y*1.7)'";
    let mut a: Vec<OsString> = [
        "-y", "-v", "error", "-f", "lavfi", "-i", fine, "-c:v", "ffv1",
    ]
    .map(OsString::from)
    .into();
    a.push(src.clone().into());
    ovs_media::run(&ovs_media::ffmpeg_path().unwrap(), &a, Default::default())
        .await
        .unwrap();
    let mut made = vec![];
    for steadied in [false, true] {
        let (mut project, mut seq) = create_project(
            "t",
            CreateProjectOpts {
                fps: Some(FPS),
                width: Some(320),
                height: Some(180),
            },
        );
        let mut asset = common::asset("v", "fine.mkv", ovs_project::AssetKind::Video, false, None);
        (asset.duration_frames, asset.width, asset.height) = (15, Some(640.0), Some(360.0));
        project.assets.insert("v".into(), asset);
        let Item::Clip(mut c) = common::clip("c", 0, 6, "v") else {
            unreachable!()
        };
        c.steady = steadied.then_some(Steady {
            amount: 1.0,
            zoom: 1.0,
        });
        seq.tracks[0].items = vec![Item::Clip(c)];
        let out = tmp.join(format!("{steadied}.mp4"));
        let (tx, rx) = mpsc::channel(4096);
        drop(rx);
        let mut preset = small();
        (preset.width, preset.height) = (640, 360);
        render_timeline(TimelineRenderReq {
            project_dir: tmp.clone(),
            seq_id: seq.id.clone(),
            state: Arc::new(State::new(project, vec![seq])),
            preset,
            out_file: out.clone(),
            chunk_sec: Some(60.0),
            cancel: CancellationToken::new(),
            progress: tx,
            runtime_js: ovs_render::scene::scene_runtime_path(),
            range: None,
        })
        .await
        .unwrap();
        made.push(detail(&out).await);
    }
    println!("detail as filmed {:.1}, steadied {:.1}", made[0], made[1]);
    assert!(made[0] > 10.0 && made[1] > 0.85 * made[0], "{made:?}");
    let _ = std::fs::remove_dir_all(&tmp);
}

/// 60 pictures of 320x180 of a still pattern, shaken a whole number of pixels each, with its number in two grey patches in
/// the middle; with a sound that starts at 0. The pictures start `late` (seconds), and `uneven` filters give them other times.
async fn numbered(out: &Path, late: &str, uneven: &str) {
    let shake = "x='40-round(6*sin(n*1.3))':y='40-round(4*cos(n*2.1))'";
    let patch = |level: &str| {
        format!("color=gray:s=24x24:r=30,format=yuv444p,geq=lum='{level}':cb=128:cr=128")
    };
    let graph = format!(
        "testsrc2=s=400x260:r=30:d=0.03,loop=-1:1,setpts=N/30/TB,format=yuv444p,crop=320:180:{shake}:exact=1[a];\
         {}[p];{}[q];[a][p]overlay=130:78:format=yuv444[b];[b][q]overlay=166:78:format=yuv444,format=yuv420p,trim=end_frame=60{uneven}",
        patch("30+mod(N,8)*25"),
        patch("30+floor(N/8)*25")
    );
    let video = out.with_extension("pictures.mkv");
    let run = async |args: &[&str]| {
        let mut a: Vec<OsString> = ["-y", "-hide_banner", "-v", "error"]
            .map(OsString::from)
            .into();
        a.extend(args.iter().map(OsString::from));
        ovs_media::run(&ovs_media::ffmpeg_path().unwrap(), &a, Default::default())
            .await
            .unwrap();
    };
    let (video, out) = (video.to_str().unwrap(), out.to_str().unwrap());
    run(&[
        "-f",
        "lavfi",
        "-i",
        &graph,
        "-fps_mode",
        "passthrough",
        "-enc_time_base",
        "1/1000",
        "-c:v",
        "ffv1",
        video,
    ])
    .await;
    let sound = "sine=f=330:r=48000:d=2.6";
    run(&[
        "-itsoffset",
        late,
        "-i",
        video,
        "-f",
        "lavfi",
        "-i",
        sound,
        "-map",
        "0:v",
        "-map",
        "1:a",
        "-c:v",
        "copy",
        "-c:a",
        "pcm_s16le",
        "-avoid_negative_ts",
        "disabled",
        out,
    ])
    .await;
}

/// Every frame's brightness, a little blurred so that a small shift changes it evenly.
async fn lumas(file: &Path) -> Vec<Vec<u8>> {
    let raw = file.with_extension("y");
    let mut a: Vec<OsString> = ["-y", "-hide_banner", "-v", "error", "-i"]
        .map(OsString::from)
        .into();
    a.push(file.into());
    a.extend(
        [
            "-an",
            "-vf",
            "format=yuv420p,extractplanes=y,avgblur=3",
            "-f",
            "rawvideo",
        ]
        .map(OsString::from),
    );
    a.push(raw.clone().into());
    ovs_media::run(&ovs_media::ffmpeg_path().unwrap(), &a, Default::default())
        .await
        .unwrap();
    let all = std::fs::read(raw).unwrap();
    all.as_chunks::<{ 320 * 180 }>()
        .0
        .iter()
        .map(|f| f.to_vec())
        .collect()
}

/// The number in a picture's patches.
fn number(y: &[u8]) -> i64 {
    let digit = |x: usize| {
        let sum: u32 = (88..92)
            .flat_map(|r| (x..x + 4).map(move |c| u32::from(y[r * 320 + c])))
            .sum();
        ((f64::from(sum) / 16.0 - 30.0) / 25.0).round() as i64
    };
    digit(140) + 8 * digit(176)
}

/// How far picture `b` lies from picture `a`, a pixel or two at most, in pixels: the one shift that explains best how
/// they differ, away from the edges and the patches. No part of OVS's own measuring.
fn shift(a: &[u8], b: &[u8]) -> (f64, f64) {
    let (mut xx, mut xy, mut yy, mut xt, mut yt) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for y in (20..160).step_by(2) {
        for x in (20..300).step_by(2) {
            if (110..210).contains(&x) && (58..122).contains(&y) {
                continue;
            }
            let i = y * 320 + x;
            let mid = |k: usize| (f64::from(a[k]) + f64::from(b[k])) / 2.0;
            let (gx, gy) = (
                (mid(i + 1) - mid(i - 1)) / 2.0,
                (mid(i + 320) - mid(i - 320)) / 2.0,
            );
            let t = f64::from(a[i]) - f64::from(b[i]);
            xx += gx * gx;
            xy += gx * gy;
            yy += gy * gy;
            xt += gx * t;
            yt += gy * t;
        }
    }
    let det = xx * yy - xy * xy;
    ((yy * xt - xy * yt) / det, (xx * yt - xy * xt) / det)
}

/// How far the picture wanders through `frames`, in pixels of a 320 wide one.
fn wander(frames: &[Vec<u8>]) -> f64 {
    let at: Vec<(f64, f64)> = frames.iter().map(|f| shift(&frames[0], f)).collect();
    let range = |v: fn(&(f64, f64)) -> f64| {
        let all = || at.iter().map(v);
        all().fold(f64::MIN, f64::max) - all().fold(f64::MAX, f64::min)
    };
    range(|p| p.0).max(range(|p| p.1))
}

/// The largest step from one picture to the next, in pixels.
fn jump(frames: &[Vec<u8>]) -> f64 {
    let step = |w: &[Vec<u8>]| shift(&w[0], &w[1]);
    (frames.windows(2).map(step))
        .map(|(x, y)| x.hypot(y))
        .fold(0.0, f64::max)
}

/// Files whose pictures start after their sound or come at uneven times, and clips that are trimmed, turned round or
/// played at another speed: each picture is moved by its own shake, in the render and in the preview's file, and both
/// show the same picture for the same frame.
#[tokio::test(flavor = "multi_thread")]
async fn a_steadied_clip_stands_still_whatever_its_file_and_speed() {
    let tmp = std::env::temp_dir()
        .join(format!("ovs-steady-odd-{}", std::process::id()))
        .join("흔들림 project");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    numbered(&tmp.join("even.mkv"), "0", "").await;
    numbered(&tmp.join("late.mkv"), "0.5", "").await;
    // Some pictures missing, the others up to a third of a frame off their time.
    let uneven =
        ",select='mod(n,7)-3',settb=1/1000,setpts='(N+floor((N+3)/6)+0.33*sin(N*2.7)+0.33)/30/TB'";
    numbered(&tmp.join("uneven.mkv"), "0", uneven).await;
    let (mut project, mut seq) = create_project(
        "t",
        CreateProjectOpts {
            fps: Some(FPS),
            width: Some(320),
            height: Some(180),
        },
    );
    for name in ["even", "late", "uneven"] {
        let mut a = common::asset(
            name,
            &format!("{name}.mkv"),
            ovs_project::AssetKind::Video,
            true,
            None,
        );
        (a.duration_frames, a.width, a.height) = (
            if name == "late" { 75 } else { 60 },
            Some(320.0),
            Some(180.0),
        );
        project.assets.insert(name.into(), a);
    }
    // Its sound goes on for 18 frames after its last picture, which stands still there where it was steadied to.
    let mut long = project.assets["even"].clone();
    (long.id, long.duration_frames) = ("long".into(), 78);
    project.assets.insert("long".into(), long);
    // The file, the source frames of the clip, and its speed.
    let cases: [(&str, (i64, i64), Option<f64>); 10] = [
        ("even", (0, 24), None),
        ("even", (36, 60), None),
        ("late", (4, 32), None),
        ("uneven", (10, 34), None),
        ("even", (12, 36), Some(-1.0)),
        ("late", (13, 53), Some(2.0)),
        ("uneven", (8, 48), Some(-2.0)),
        ("even", (10, 26), Some(0.5)),
        ("long", (44, 74), None),
        ("long", (44, 74), Some(-1.0)),
    ];
    let steady = Steady {
        amount: 1.0,
        zoom: 1.12,
    };
    let mut start = 0;
    let mut clips = vec![];
    for (i, (name, source, speed)) in cases.iter().enumerate() {
        let len = ((source.1 - source.0) as f64 / speed.unwrap_or(1.0).abs()) as i64;
        let Item::Clip(mut c) = common::clip(&format!("c{i}"), start, len, name) else {
            unreachable!()
        };
        (c.r#in, c.out) = *source;
        c.steady = Some(steady);
        if let Some(s) = speed {
            c.speed = Some(Keyed::Num(*s));
            c.speed_from = Some(if *s < 0.0 { source.1 } else { source.0 });
            c.duration = Some(len);
        }
        start += len;
        clips.push(c);
    }
    seq.tracks[0].items = clips.iter().cloned().map(Item::Clip).collect();
    let seq_id = seq.id.clone();
    let state = Arc::new(State::new(project, vec![seq]));
    let out = tmp.join("odd.mp4");
    let (tx, rx) = mpsc::channel(4096);
    drop(rx);
    render_timeline(TimelineRenderReq {
        project_dir: tmp.clone(),
        state: state.clone(),
        seq_id,
        preset: small(),
        out_file: out.clone(),
        chunk_sec: Some(60.0),
        cancel: CancellationToken::new(),
        progress: tx,
        runtime_js: ovs_render::scene::scene_runtime_path(),
        range: None,
    })
    .await
    .unwrap();
    let export = lumas(&out).await;
    assert_eq!(export.len() as i64, start);
    let mut faults = vec![];
    for (i, (c, (name, _, speed))) in clips.iter().zip(cases).enumerate() {
        // The stretch the studio asks for, and the clip played from it.
        let range = (c.r#in.saturating_sub(2).max(0), c.out + 2);
        let dest = tmp.join(format!("preview{i}.webm"));
        steadied_proxy(SteadiedProxy {
            project_dir: tmp.clone(),
            state: state.clone(),
            asset: name.into(),
            range,
            steady,
            mask: None,
            height: 180,
            encoder: String::new(),
            dest: dest.clone(),
            cancel: CancellationToken::new(),
            progress: None,
        })
        .await
        .unwrap();
        let file = lumas(&dest).await;
        let n = c.duration.unwrap_or(c.out - c.r#in);
        let preview: Vec<Vec<u8>> = (0..n)
            .map(|t| file[(c.shown_frame_at(t) - range.0) as usize].clone())
            .collect();
        let shown = &export[c.start as usize..(c.start + n) as usize];
        let numbers = |v: &[Vec<u8>]| v.iter().map(|f| number(f)).collect::<Vec<_>>();
        let (a, b) = (numbers(shown), numbers(&preview));
        let (wa, wb) = (wander(shown), wander(&preview));
        let (ja, jb) = (jump(shown), jump(&preview));
        println!(
            "{name} {speed:?} {:?}: wanders {wa:.2} in the render, {wb:.2} in the preview, steps {ja:.2} and {jb:.2} (px of 320); {a:?}",
            (c.r#in, c.out)
        );
        if a != b {
            faults.push(format!(
                "{name} {speed:?}: the render shows {a:?}, the preview {b:?}"
            ));
        }
        // The even file's numbers are its frames.
        let own = (0..n).map(|t| c.shown_frame_at(t).min(59));
        if matches!(name, "even" | "long") && a != own.collect::<Vec<_>>() {
            faults.push(format!("{name} {speed:?}: shows {a:?}"));
        }
        // The late file's first picture stands for half a second, off the middle of the shake: from there it goes slowly.
        let most = if name == "late" { 4.0 } else { 0.7 };
        if wa.max(wb) > most || ja.max(jb) > 0.5 {
            faults.push(format!(
                "{name} {speed:?}: wanders {wa:.2} and {wb:.2}, steps {ja:.2} and {jb:.2}"
            ));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
    let _ = std::fs::remove_dir_all(tmp.parent().unwrap());
}
