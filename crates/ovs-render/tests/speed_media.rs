//! Speed media: a clip's reversed intermediate. Needs ffmpeg (OVS_FFMPEG or PATH); without it the tests print a skip
//! reason and return.

use ovs_media::{RunOpts, ffmpeg_path, run};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const FPS: f64 = 30.0;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir()
        .join(format!("ovs-speed-media-{}-{name}", std::process::id()))
        .join("테스트 폴더");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn os(a: &[&str]) -> Vec<OsString> {
    a.iter().map(OsString::from).collect()
}

async fn ff(mut a: Vec<OsString>, out: &Path) {
    let mut full = os(&["-y", "-hide_banner", "-loglevel", "error"]);
    full.append(&mut a);
    full.push(out.as_os_str().to_owned());
    run(&ffmpeg_path().unwrap(), &full, RunOpts::default())
        .await
        .expect("ffmpeg");
}

#[tokio::test]
async fn reversed_file_is_the_range_backwards_and_cached() {
    if ffmpeg_path().is_err() {
        eprintln!("SKIP: ffmpeg not found (set OVS_FFMPEG)");
        return;
    }
    let dir = tmp("reversed");
    let project = dir.join("프로젝트");
    // 60 gray frames, frame N at level N * 4; large enough for any hardware encoder.
    let src = dir.join("원본 클립.mkv");
    ff(
        os(&[
            "-f",
            "lavfi",
            "-i",
            "color=black:s=192x108:r=30,format=gray,geq=lum='N*4'",
            "-frames:v",
            "60",
            "-c:v",
            "ffv1",
        ]),
        &src,
    )
    .await;
    let rev = ovs_render::speed_media::reversed_file(&src, (3, 50), FPS, false, &project)
        .await
        .unwrap();
    assert!(rev.starts_with(project.join("cache").join("speed")));
    assert_eq!(rev.extension().unwrap(), "mkv");
    let raw = dir.join("frames.gray");
    let mut a = os(&["-i"]);
    a.push(rev.clone().into_os_string());
    a.extend(os(&["-f", "rawvideo", "-pix_fmt", "gray"]));
    ff(a, &raw).await;
    let got: Vec<i64> = std::fs::read(&raw)
        .unwrap()
        .chunks(192 * 108)
        .map(|f| (f.iter().map(|&b| b as f64).sum::<f64>() / f.len() as f64 / 4.0).round() as i64)
        .collect();
    // 47 frames: a one-second piece and a shorter one, joined last first.
    assert_eq!(got, (3..50).rev().collect::<Vec<_>>());
    let before = std::fs::metadata(&rev).unwrap().modified().unwrap();
    assert_eq!(
        ovs_render::speed_media::reversed_file(&src, (3, 50), FPS, false, &project)
            .await
            .unwrap(),
        rev
    );
    // A hit is not made again (the same bytes) but counts as a use: its time moves up, never back.
    assert!(std::fs::metadata(&rev).unwrap().modified().unwrap() >= before);
}
