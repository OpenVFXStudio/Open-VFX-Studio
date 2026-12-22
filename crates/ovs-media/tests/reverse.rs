//! `reverse_range`: a clip's frames written last first, made one piece at a time. Needs ffmpeg (OVS_FFMPEG or PATH);
//! without it the tests print a skip reason and return.

use ovs_media::*;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const W: usize = 64;
const H: usize = 36;

/// A fresh folder whose path has a space and Korean, like a real project.
fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir()
        .join(format!("ovs-reverse-{}-{name}", std::process::id()))
        .join("테스트 폴더");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn os(a: &[&str]) -> Vec<OsString> {
    a.iter().map(OsString::from).collect()
}

/// 60 gray frames at 30 fps; frame N has the level N * 4.
async fn gray_source(dir: &Path) -> PathBuf {
    let src = dir.join("원본 클립.mkv");
    let mut a = os(&[
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "color=black:s=64x36:r=30,format=gray,geq=lum='N*4'",
        "-frames:v",
        "60",
        "-c:v",
        "ffv1",
    ]);
    a.push(src.clone().into_os_string());
    run(&ffmpeg_path().unwrap(), &a, RunOpts::default())
        .await
        .expect("make the gray source");
    src
}

/// Each frame's index, read back from its mean level.
async fn indices(file: &Path) -> Vec<i64> {
    let raw = file.with_extension("gray");
    let mut a = os(&["-y", "-hide_banner", "-loglevel", "error", "-i"]);
    a.push(file.as_os_str().to_owned());
    a.extend(os(&["-f", "rawvideo", "-pix_fmt", "gray"]));
    a.push(raw.clone().into_os_string());
    run(&ffmpeg_path().unwrap(), &a, RunOpts::default())
        .await
        .expect("read the frames back");
    let bytes = std::fs::read(&raw).unwrap();
    bytes
        .chunks(W * H)
        .map(|f| {
            let mean = f.iter().map(|&b| b as f64).sum::<f64>() / f.len() as f64;
            (mean / 4.0).round() as i64
        })
        .collect()
}

/// The source's colour tag changes inside a piece: ffmpeg started the piece over there and lost the frames before.
#[tokio::test]
async fn a_colour_tag_that_changes_inside_a_piece_loses_no_frame() {
    let dir = tmp("retagged");
    let src = crate::media::retagged(&dir).await;
    let dest = dir.join("뒤로 재생.mkv");
    let mut opts = ReverseOpts::new(30.0);
    opts.piece_frames = Some(100);
    reverse_range(&src, 10, 100, &dest, opts).await.unwrap();
    // Source frames 10..110 backwards: 50 dark ones (from 60 on), then 50 white ones.
    let raw = dest.with_extension("gray");
    let mut a = os(&["-y", "-hide_banner", "-loglevel", "error", "-i"]);
    a.push(dest.into_os_string());
    a.extend(os(&[
        "-vf",
        "scale=1:1",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "gray",
    ]));
    a.push(raw.clone().into_os_string());
    run(&ffmpeg_path().unwrap(), &a, RunOpts::default())
        .await
        .unwrap();
    let white: Vec<bool> = std::fs::read(&raw)
        .unwrap()
        .iter()
        .map(|&g| g > 128)
        .collect();
    assert_eq!(white, [[false; 50], [true; 50]].concat());
}

#[tokio::test]
async fn reverse_range_reads_only_the_range_in_pieces() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("pieces");
    let src = gray_source(&dir).await;
    let dest = dir.join("뒤로 재생.mkv");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let mut opts = ReverseOpts::new(30.0);
    opts.piece_frames = Some(7);
    opts.on_progress = Some(Box::new(move |f| s.lock().unwrap().push(f)));
    reverse_range(&src, 13, 28, &dest, opts).await.unwrap();

    assert_eq!(indices(&dest).await, (13..=40).rev().collect::<Vec<_>>());
    assert_eq!(
        *seen.lock().unwrap(),
        vec![0.25, 0.5, 0.75, 1.0],
        "one call per piece"
    );
    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".mkv"))
        .collect();
    left.sort();
    assert_eq!(
        left,
        ["뒤로 재생.mkv", "원본 클립.mkv"],
        "no pieces or temp files left"
    );
    assert_eq!(
        std::fs::read_dir(&dir)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().path().is_dir())
            .count(),
        0,
        "the pieces' folder is gone"
    );
}

#[tokio::test]
async fn a_short_last_piece_and_a_smaller_picture() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("short");
    let src = gray_source(&dir).await;
    let dest = dir.join("작게.mkv");
    let mut opts = ReverseOpts::new(30.0);
    opts.piece_frames = Some(4);
    opts.height = Some(18);
    reverse_range(&src, 0, 10, &dest, opts).await.unwrap();
    assert_eq!(probe(&dest).await.unwrap().height, Some(18));
    let raw = {
        let a = |p: &Path| p.as_os_str().to_owned();
        let out = dest.with_extension("gray");
        let mut args = os(&["-y", "-hide_banner", "-loglevel", "error", "-i"]);
        args.push(a(&dest));
        args.extend(os(&[
            "-vf",
            "scale=64:36",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "gray",
        ]));
        args.push(a(&out));
        run(&ffmpeg_path().unwrap(), &args, RunOpts::default())
            .await
            .unwrap();
        std::fs::read(&out).unwrap()
    };
    let got: Vec<i64> = raw
        .chunks(W * H)
        .map(|f| (f.iter().map(|&b| b as f64).sum::<f64>() / f.len() as f64 / 4.0).round() as i64)
        .collect();
    assert_eq!(got, (0..10).rev().collect::<Vec<_>>());
}

#[tokio::test]
async fn reverse_range_refuses_gpl_encoders_and_empty_ranges() {
    let dir = tmp("refuse");
    let src = dir.join("없음.mkv");
    let dest = dir.join("out.mkv");
    let mut opts = ReverseOpts::new(30.0);
    opts.encoder = Some("libx264".into());
    assert!(matches!(
        reverse_range(&src, 0, 10, &dest, opts).await,
        Err(MediaError::EncoderNotAllowed(_))
    ));
    assert!(matches!(
        reverse_range(&src, 0, 0, &dest, ReverseOpts::new(30.0)).await,
        Err(MediaError::Invalid(_))
    ));
    assert!(matches!(
        reverse_range(&src, -1, 5, &dest, ReverseOpts::new(30.0)).await,
        Err(MediaError::Invalid(_))
    ));
}

/// Cancelled while ffmpeg is writing a piece: the call says so, and the pieces' folder and the half-made file go
/// (a killed ffmpeg can hold its file a moment on Windows; the folder is removed once it lets go).
#[tokio::test]
async fn a_cancelled_reverse_leaves_nothing_behind() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("cancel");
    let src = dir.join("긴 클립.mkv");
    let mut a = os(&[
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=1280x720:rate=30:duration=8",
        "-c:v",
        "ffv1",
    ]);
    a.push(src.clone().into_os_string());
    run(&ffmpeg_path().unwrap(), &a, RunOpts::default())
        .await
        .unwrap();
    let dest = dir.join("뒤로 재생.mkv");
    let token = CancellationToken::new();
    let mut opts = ReverseOpts::new(30.0);
    opts.cancel = Some(token.clone());
    // After the first piece, cancel a moment into the second one's ffmpeg run.
    opts.on_progress = Some(Box::new(move |_| {
        let t = token.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(40));
            t.cancel();
        });
    }));
    let r = reverse_range(&src, 0, 240, &dest, opts).await;
    assert!(matches!(r, Err(MediaError::Cancelled)), "{r:?}");
    let mut left = vec![];
    for _ in 0..100 {
        left = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n != "긴 클립.mkv")
            .collect();
        if left.is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(left.is_empty(), "left behind: {left:?}");
}
