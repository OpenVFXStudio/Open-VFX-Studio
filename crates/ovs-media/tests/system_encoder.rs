//! The system's own H.264 encoder: `h264_mf` (Windows, in software), what a computer without a usable graphics card makes
//! proxies, reversed previews and renders with, and `h264_videotoolbox`, what every Mac makes them with. Needs ffmpeg
//! (`OVS_FFMPEG`), and on Windows Media Foundation; without either the test prints a skip reason and returns. On a Mac it is
//! never skipped.
use ovs_media::*;
use std::path::Path;

pub(crate) const SYSTEM_H264: &str = if cfg!(target_os = "macos") {
    "h264_videotoolbox"
} else {
    "h264_mf"
};

async fn ff(args: &[&str]) -> Result<RunOutput> {
    let args: Vec<_> = args.iter().map(std::ffi::OsString::from).collect();
    run(&ffmpeg_path()?, &args, RunOpts::default()).await
}

/// One word for each frame of a file, in the order they are shown: `I`, `P`, `B`, with `K` for a keyframe; then how the
/// picture is stored.
async fn frames(file: &Path) -> (String, String) {
    let show = "stream=pix_fmt,r_frame_rate:frame=key_frame,pict_type";
    let mut args: Vec<std::ffi::OsString> = [
        "-v",
        "error",
        "-select_streams",
        "v",
        "-show_entries",
        show,
        "-of",
        "json",
    ]
    .map(Into::into)
    .into();
    args.push(file.into());
    let out = run(&ffprobe_path().unwrap(), &args, RunOpts::default()).await;
    let v: serde_json::Value = serde_json::from_str(&out.unwrap().stdout).unwrap();
    let word = |f: &serde_json::Value| match f["key_frame"].as_i64() {
        Some(1) => "K".to_string(),
        _ => f["pict_type"].as_str().unwrap().to_string(),
    };
    let s = &v["streams"][0];
    let kept = format!("{} {}", s["pix_fmt"], s["r_frame_rate"]).replace('"', "");
    (
        v["frames"].as_array().unwrap().iter().map(word).collect(),
        kept,
    )
}

#[tokio::test]
async fn the_systems_encoder_is_found() {
    if !cfg!(target_os = "macos") {
        return; // Windows N has none, and a graphics card's comes first
    }
    assert_eq!(h264_encoder().await.unwrap(), "h264_videotoolbox");
    assert_eq!(software_h264().await.unwrap(), "h264_videotoolbox");
    assert_eq!(hevc_for(64, 36).await.unwrap(), "hevc_videotoolbox");
}

#[tokio::test]
async fn the_systems_encoder_makes_proxies_and_pieces_that_join() {
    let can = [
        "-f",
        "lavfi",
        "-i",
        "color=s=64x36:d=0.1",
        "-c:v",
        SYSTEM_H264,
        "-f",
        "null",
        "-",
    ];
    if !cfg!(target_os = "macos") && ff(&can).await.is_err() {
        eprintln!("SKIP: no h264_mf here (ffmpeg missing, or a Windows without Media Foundation)");
        return;
    }
    let dir = std::env::temp_dir()
        .join(format!("ovs-media-own-{}", std::process::id()))
        .join("시스템 인코더");
    std::fs::create_dir_all(&dir).unwrap();
    // Each frame has a level of its own, so a joined file shows which frame is where.
    let src = dir.join("원본.mkv");
    let levels = "color=black:s=320x180:r=30:d=1,format=gray,geq=lum='16+N*7'";
    let sound = [
        "-f",
        "lavfi",
        "-i",
        "sine=d=1",
        "-c:v",
        "ffv1",
        "-c:a",
        "pcm_s16le",
    ];
    let mut make = vec!["-y", "-f", "lavfi", "-i", levels];
    make.extend(sound);
    make.push(src.to_str().unwrap());
    ff(&make).await.unwrap();

    // A proxy: a keyframe every 15 frames and no B-frames (the preview seeks and plays it), 4:2:0.
    let proxy = dir.join("프록시.mp4");
    let mut opts = ProxyOpts::new(30.0);
    (opts.height, opts.encoder) = (Some(180), Some(SYSTEM_H264.into()));
    make_proxy(&src, &proxy, opts).await.unwrap();
    let run14 = "P".repeat(14);
    let (types, kept) = frames(&proxy).await;
    assert_eq!(types, format!("K{run14}K{run14}"));
    assert_eq!(kept, "yuv420p 30/1");
    assert!(probe(&proxy).await.unwrap().has_audio);

    // Pieces of 10 frames, joined without encoding again: every frame there, once, in its place.
    let joined = dir.join("거꾸로.mp4");
    let mut opts = ReverseOpts::new(30.0);
    (opts.encoder, opts.piece_frames) = (Some(SYSTEM_H264.into()), Some(10));
    opts.quality_args = proxy_encoder_args(SYSTEM_H264, 320, 180)
        .unwrap()
        .split_off(2);
    reverse_range(&src, 0, 30, &joined, opts).await.unwrap();
    let raw = dir.join("거꾸로.gray");
    let read = [
        "-y",
        "-i",
        joined.to_str().unwrap(),
        "-f",
        "rawvideo",
        "-pix_fmt",
        "gray",
    ];
    ff(&[&read[..], &[raw.to_str().unwrap()]].concat())
        .await
        .unwrap();
    let level = |f: &[u8]| f.iter().map(|&b| f64::from(b)).sum::<f64>() / f.len() as f64;
    let seen: Vec<f64> = std::fs::read(&raw)
        .unwrap()
        .chunks(320 * 180)
        .map(level)
        .collect();
    assert_eq!(seen.len(), 30);
    assert!(
        seen.windows(2).all(|w| (w[0] - w[1] - 7.0).abs() < 3.0),
        "{seen:?}"
    );

    // The render's own reversed file is a Matroska file; its last piece can be a few frames, and is where it belongs in time
    // all the same. (Not from the file's first frame: a piece from there starts at nought by itself.)
    for (ext, from, n) in [
        ("mkv", 8, 11),
        ("mkv", 8, 22),
        ("mkv", 5, 25),
        ("mp4", 8, 22),
    ] {
        let joined = dir.join(format!("거꾸로 {n}.{ext}"));
        let mut opts = ReverseOpts::new(30.0);
        (opts.encoder, opts.piece_frames) = (Some(SYSTEM_H264.into()), Some(10));
        opts.quality_args = ["-b:v", "2M"].map(String::from).into();
        reverse_range(&src, from, n, &joined, opts).await.unwrap();
        let read = ["-y", "-i", joined.to_str().unwrap(), "-vf", "fps=30"];
        let to = ["-f", "rawvideo", "-pix_fmt", "gray", raw.to_str().unwrap()];
        ff(&[read, to].concat()).await.unwrap();
        let seen = std::fs::read(&raw).unwrap();
        // (Level 16 is frame 0's, and each has seven more.)
        let seen: Vec<i64> = (seen.chunks(320 * 180))
            .map(|f| ((level(f) - 16.0) / 7.0).round() as i64)
            .collect();
        assert_eq!(seen.len() as i64, n, "{ext} {n}: {:?}", &seen[..n as usize]);
        assert!(
            seen.iter().copied().eq((from..from + n).rev()),
            "{ext} {n}: {seen:?}"
        );
    }
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
}
