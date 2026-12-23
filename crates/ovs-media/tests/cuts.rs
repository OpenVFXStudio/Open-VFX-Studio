//! Where a file cuts ([`ovs_media::track::cuts_in`]), on made videos.
use ovs_media::CancellationToken;
use ovs_media::track::cuts_in;

/// Three places of 40 frames each, put together by `join` (`[a]`, `[b]` and `[c]` are the places) into `n` frames.
async fn cuts(name: &str, n: i64, join: &str) -> Vec<i64> {
    let dir = std::env::temp_dir().join(format!("ovs-cuts-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{name} 100%.mp4"));
    let graph = format!(
        "testsrc2=s=320x180:r=30,trim=end_frame=40[a];mandelbrot=s=320x180:r=30:start_scale=0.4,trim=end_frame=40[b];\
         smptebars=s=320x180:r=30,trim=end_frame=40[c];{join},format=yuv420p[v]"
    );
    let ok = std::process::Command::new(ovs_media::ffmpeg_path().expect("ffmpeg (set OVS_FFMPEG)"))
        .args([
            "-nostdin",
            "-y",
            "-loglevel",
            "error",
            "-filter_complex",
            &graph,
            "-map",
            "[v]",
            "-c:v",
            "mpeg4",
            "-q:v",
            "3",
        ])
        .arg(&file)
        .status()
        .unwrap();
    assert!(ok.success(), "{name}");
    let found = cuts_in(&file, (0, n), 30.0, &CancellationToken::new(), None).await;
    let _ = std::fs::remove_dir_all(&dir);
    found.unwrap()
}

#[tokio::test]
async fn hard_cuts_are_found_to_the_frame() {
    assert_eq!(
        cuts("cut", 120, "[a][b][c]concat=n=3:v=1:a=0").await,
        [40, 80]
    );
}

#[tokio::test]
async fn a_dissolve_a_flash_and_a_zoom_are_no_cuts() {
    let dissolve = "[a][b]xfade=duration=0.8:offset=0.5[d];[c]nullsink;[d]null";
    assert!(cuts("dissolve", 55, dissolve).await.is_empty());
    let flash =
        "[b]drawbox=c=white:t=fill:enable='between(n,20,21)'[f];[a]nullsink;[c]nullsink;[f]null";
    assert!(cuts("flash", 40, flash).await.is_empty());
    let zoom =
        "[a]scale=w='320+16*n':h=-2:eval=frame,crop=320:180[z];[b]nullsink;[c]nullsink;[z]null";
    assert!(cuts("zoom", 40, zoom).await.is_empty());
}
