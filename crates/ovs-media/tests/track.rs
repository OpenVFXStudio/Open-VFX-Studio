//! Measuring how a picture moves, on made clips moved by known amounts. Needs ffmpeg (OVS_FFMPEG or PATH); without it
//! the tests print a skip reason and return.
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use ovs_media::track::{MovesReq, moves_kept, moves_of, picture_moves};
use ovs_media::{CancellationToken, MediaError, RunOpts, ffmpeg_path, run};

const W: f64 = 320.0;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir()
        .join(format!("ovs-track-{}-{name}", std::process::id()))
        .join("테스트 폴더");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Where the shaking camera has the picture on frame `n`, in pixels (as the filter below moves it).
fn shaken(n: i64) -> (f64, f64) {
    let n = n as f64;
    (
        (6.0 * (n * 1.3).sin()).round(),
        (4.0 * (n * 2.1).cos()).round(),
    )
}

/// `frames` frames of 320x180 at 30 fps cut out of a larger still pattern, moved by [`shaken`], with a sound (ffmpeg
/// writes a file's frames another way when it has more than a picture).
async fn shaky(dir: &Path, frames: i64) -> PathBuf {
    let out = dir.join("흔들린 영상.mkv");
    let mut a: Vec<OsString> = [
        "-y",
        "-hide_banner",
        "-v",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=400x260:r=30:d=0.03,loop=-1:1,setpts=N/30/TB,crop=320:180:x='40-round(6*sin(n*1.3))':y='40-round(4*cos(n*2.1))':exact=1",
        "-f",
        "lavfi",
        "-i",
        "sine=f=440:r=48000:d=0.5",
        "-c:a",
        "pcm_s16le",
        "-frames:v",
        &frames.to_string(),
        "-pix_fmt",
        "gray",
        "-c:v",
        "ffv1",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    a.push(out.clone().into_os_string());
    run(&ffmpeg_path().unwrap(), &a, RunOpts::default())
        .await
        .expect("make the shaken clip");
    out
}

#[tokio::test]
async fn a_shaken_clip_gives_back_the_shake_it_was_made_with() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("shaken");
    let src = shaky(&dir, 20).await;
    let none = CancellationToken::new();
    // Asked for more than there is: the moves end with the file.
    let moves = picture_moves(&src, (5, 60), 30.0, &none, None)
        .await
        .unwrap();
    assert_eq!(moves.len(), 15);
    for (k, m) in moves.iter().enumerate() {
        let f = 5 + k as i64;
        let (a, b) = (shaken(f - 1), shaken(f));
        let (dx, dy) = (m.motion.x * W, m.motion.y * W);
        assert!(
            (dx - (b.0 - a.0)).abs() < 0.25 && (dy - (b.1 - a.1)).abs() < 0.25,
            "frame {f}: {dx:.2},{dy:.2} for {a:?} to {b:?}"
        );
        assert!(m.motion.turn.abs() < 0.002 && (m.motion.size - 1.0).abs() < 0.003);
        assert!(m.sure > 0.6, "frame {f}: {}", m.sure);
    }

    // Kept in the project: measured once, read again without the file.
    let kept = dir.join("cache");
    let range = (3, 18);
    assert!(!moves_kept(&kept, range));
    let heard = Arc::new(Mutex::new(vec![]));
    let h = heard.clone();
    let first = moves_of(MovesReq {
        dir: &kept,
        src: &src,
        range,
        fps: 30.0,
        cancel: &none,
        progress: Some(Arc::new(move |f| h.lock().unwrap().push(f))),
    })
    .await
    .unwrap();
    assert!(!heard.lock().unwrap().is_empty());
    assert!(moves_kept(&kept, range));
    assert!((first.at(5).motion.x - moves[0].motion.x).abs() < 1e-6);
    assert_eq!(first.at(0).sure, 0.0, "nothing before the first frame");
    assert_eq!(first.at(40).sure, 0.0, "nothing after the last");
    let again = moves_of(MovesReq {
        dir: &kept,
        src: Path::new("gone.mkv"),
        range,
        fps: 30.0,
        cancel: &none,
        progress: None,
    })
    .await
    .unwrap();
    assert_eq!(again, first);

    // Cancelled: an error, and nothing kept.
    let stop = CancellationToken::new();
    stop.cancel();
    let other = dir.join("other");
    let r = moves_of(MovesReq {
        dir: &other,
        src: &src,
        range,
        fps: 30.0,
        cancel: &stop,
        progress: None,
    })
    .await;
    assert!(matches!(r, Err(MediaError::Cancelled)), "{r:?}");
    assert!(!other.exists());
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}
