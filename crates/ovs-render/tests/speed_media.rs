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

/// Pruning looks first (`prune_media_plan`, the times then), and removes each file it picked only if, at that moment,
/// no use holds it and it was not touched since (a render or the preview found it in the cache meanwhile).
#[test]
fn pruning_leaves_speed_media_held_or_used_since_it_looked() {
    use ovs_render::speed_media::{
        MediaHold, media_held, prune_media, prune_media_plan, prune_media_remove, touch,
    };
    use std::collections::HashSet;
    use std::time::{Duration, SystemTime};
    let dir = tmp("prune-held").join("cache").join("speed");
    std::fs::create_dir_all(&dir).unwrap();
    let old = SystemTime::now() - Duration::from_secs(5000);
    let file = |n: &str| dir.join(format!("{n}.mkv"));
    for n in ["a", "b", "c"] {
        std::fs::write(file(n), [0u8; 10]).unwrap();
        let f = std::fs::File::options().write(true).open(file(n)).unwrap();
        f.set_modified(old).unwrap();
    }
    let age = Duration::from_secs(600);
    // Every file is old and past a count of none: all three are picked.
    let plan = prune_media_plan(&dir, "mkv", 0, u64::MAX, age, &HashSet::new());
    assert_eq!(plan.len(), 3);
    // Meanwhile a render holds a (named as the render names it: another spelling of the folder) and the preview
    // finds b in the cache (touching it).
    let mut hold = MediaHold::default();
    let spelled = dir.join(".").join("a.mkv");
    hold.hold(&spelled);
    assert!(media_held(&file("a")));
    touch(&file("b"));
    prune_media_remove(plan);
    let exists = |n: &str| file(n).exists();
    assert!(exists("a") && exists("b") && !exists("c"));
    // Let go, a goes like any other old file (b is young now).
    drop(hold);
    assert!(!media_held(&file("a")));
    prune_media(&dir, "mkv", 0, u64::MAX, age, &HashSet::new());
    assert!(!exists("a") && exists("b"));
}
