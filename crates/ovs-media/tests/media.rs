//! Port of packages/media/test/media.test.ts. Needs ffmpeg/ffprobe (OVS_FFMPEG/OVS_FFPROBE or PATH);
//! without them the ffmpeg-backed tests print a skip reason and return.

use ovs_media::*;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::OnceCell;

macro_rules! require_ffmpeg {
    () => {
        if ffmpeg_path().is_err() || ffprobe_path().is_err() {
            eprintln!(
                "SKIP {}: ffmpeg/ffprobe not found (set OVS_FFMPEG and OVS_FFPROBE)",
                module_path!()
            );
            return;
        }
    };
}

fn args(a: &[&str]) -> Vec<OsString> {
    a.iter().map(OsString::from).collect()
}

struct Fixtures {
    /// Media lives in a dir with spaces + Korean, like a real user project.
    dir: PathBuf,
}

impl Fixtures {
    fn bars(&self) -> PathBuf {
        self.dir.join("bars-5s.mp4")
    }
    fn korean_clip(&self) -> PathBuf {
        self.dir.join("테스트 폴더 (1)").join("클립 1.mp4")
    }
    fn tone(&self) -> PathBuf {
        self.dir.join("tone-3s.wav")
    }
    fn alpha(&self) -> PathBuf {
        self.dir.join("투명 alpha.webm")
    }
    fn vfr(&self) -> PathBuf {
        self.dir.join("vfr-4s.mp4")
    }
}

async fn ff(a: &[&str]) {
    let mut full = args(&["-y", "-hide_banner", "-loglevel", "error"]);
    full.extend(args(a));
    run(&ffmpeg_path().unwrap(), &full, RunOpts::default())
        .await
        .expect("fixture generation");
}

async fn fixtures() -> &'static Fixtures {
    static FX: OnceCell<Fixtures> = OnceCell::const_new();
    FX.get_or_init(|| async {
        // Made once for this copy of the repository (in target/tmp, so `cargo clean` takes it). Another recipe below:
        // another number. Under a name of its own until it is whole, for tests that run at the same time.
        let kept = Path::new(env!("CARGO_TARGET_TMPDIR")).join("media-fixtures-1");
        let sub = "내 영상 프로젝트";
        if kept.is_dir() {
            return Fixtures {
                dir: kept.join(sub),
            };
        }
        let mut making = TempDir::new_in(kept.parent().unwrap(), "media-fixtures")
            .await
            .unwrap();
        let dir = making.path().join(sub);
        tokio::fs::create_dir_all(dir.join("테스트 폴더 (1)"))
            .await
            .unwrap();
        let fx = Fixtures { dir };
        let (bars, tone, vfr, kclip) = (fx.bars(), fx.tone(), fx.vfr(), fx.korean_clip());
        let s = |p: &Path| p.to_str().unwrap().to_owned();
        // Same recipes as scripts/make-fixtures.mjs (mpeg4 only for fixtures; product code never picks it).
        ff(&[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=1280x720:rate=30:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=2",
            "-c:v",
            "mpeg4",
            "-q:v",
            "5",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            "-shortest",
            &s(&bars),
        ])
        .await;
        ff(&[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=3",
            "-af",
            "volume=5",
            "-c:a",
            "pcm_s16le",
            &s(&tone),
        ])
        .await;
        ff(&[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=640x360:rate=30:duration=2",
            // A fine time base in the filter and the encoder: at testsrc2's 1/30 (ffmpeg 8) the ±0.01 s jitter rounds
            // away twice (setpts, then mpeg4), leaving a constant-rate file.
            "-vf",
            "settb=1/30000,setpts='(N/30+0.01*sin(N))/TB'",
            "-fps_mode",
            "vfr",
            "-enc_time_base",
            "1/30000",
            "-c:v",
            "mpeg4",
            "-q:v",
            "5",
            "-pix_fmt",
            "yuv420p",
            &s(&vfr),
        ])
        .await;
        tokio::fs::copy(&bars, &kclip).await.unwrap();
        ff(&[
            "-f",
            "lavfi",
            "-i",
            "color=c=red@0.5:s=64x64:r=30:d=1,format=rgba",
            "-c:v",
            "libvpx-vp9",
            "-pix_fmt",
            "yuva420p",
            "-auto-alt-ref",
            "0",
            &s(&fx.alpha()),
        ])
        .await;
        // Long source so mid-encode cancellation tests are deterministic (never finishes within a test): a short small
        // one, copied over and over. A proxy of it is as large as of any other, so it takes as long to make.
        let small = making.path().join("small.mp4");
        ff(&[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=30:duration=2",
            "-c:v",
            "mpeg4",
            "-q:v",
            "20",
            "-pix_fmt",
            "yuv420p",
            &s(&small),
        ])
        .await;
        ff(&[
            "-stream_loop",
            "299",
            "-i",
            &s(&small),
            "-c",
            "copy",
            &s(&fx.dir.join("long-600s.mp4")),
        ])
        .await;
        tokio::fs::remove_file(&small).await.unwrap();
        // Another run may have been first: its set is as good, and this one goes.
        match std::fs::rename(making.path(), &kept) {
            Ok(()) => making.keep(),
            Err(e) => assert!(kept.is_dir(), "{e}"),
        }
        Fixtures {
            dir: kept.join(sub),
        }
    })
    .await
}

fn out_dir(name: &str) -> PathBuf {
    std::env::temp_dir()
        .join(format!("ovs-media-out-{}", std::process::id()))
        .join(name)
}

// ---- planSheets (pure, always runs) ----

#[test]
fn splits_a_3_hour_source_into_sheets_below_the_jpeg_pixel_limit() {
    let tile_height = 90;
    let plan = plan_sheets(3.0 * 3600.0, 1.0, tile_height);
    assert_eq!(plan.count, 10800);
    assert!(plan.sheets.len() > 1);
    for s in &plan.sheets {
        assert!(s.rows * tile_height <= 65535);
    }
    assert_eq!(plan.sheets.iter().map(|s| s.tiles).sum::<u32>(), 10800);
    assert_eq!(plan.sheets[1].first_tile, plan.tiles_per_sheet);
}

#[test]
fn keeps_a_short_source_in_one_sheet() {
    assert_eq!(plan_sheets(5.0, 1.0, 90).sheets.len(), 1);
}

#[test]
fn limits_sheet_rows_for_tall_tiles() {
    let plan = plan_sheets(3.0 * 3600.0, 1.0, 284);
    for s in &plan.sheets {
        assert!(s.rows * 284 <= 65535);
    }
}

// ---- ffmpeg-backed ----

#[tokio::test]
async fn probes_cfr_video() {
    require_ffmpeg!();
    let p = probe(&fixtures().await.bars()).await.unwrap();
    assert_eq!(
        (p.kind, p.fps, p.width, p.height, p.has_audio, p.vfr),
        (
            MediaKind::Video,
            Some(30.0),
            Some(1280),
            Some(720),
            true,
            false
        )
    );
    assert!((p.duration_sec - 2.0).abs() < 0.5, "{}", p.duration_sec);
}

#[tokio::test]
async fn probes_audio_and_detects_vfr() {
    require_ffmpeg!();
    let fx = fixtures().await;
    assert_eq!(probe(&fx.tone()).await.unwrap().kind, MediaKind::Audio);
    assert!(probe(&fx.vfr()).await.unwrap().vfr);
}

#[tokio::test]
async fn run_reports_progress_and_rejects_on_failure() {
    require_ffmpeg!();
    let fx = fixtures().await;
    let seen = Arc::new(Mutex::new(Vec::<f64>::new()));
    let sink = seen.clone();
    let a = [
        OsString::from("-y"),
        "-v".into(),
        "error".into(),
        "-i".into(),
        fx.bars().into_os_string(),
        "-f".into(),
        "null".into(),
        "-".into(),
    ];
    let opts = RunOpts {
        on_progress: Some(Box::new(move |f| sink.lock().unwrap().push(f))),
        duration_sec: Some(2.0),
        cancel: None,
        ..Default::default()
    };
    run(&ffmpeg_path().unwrap(), &a, opts).await.unwrap();
    assert_eq!(seen.lock().unwrap().last().copied(), Some(1.0));
    let nope = out_dir("run").join("nope.mp4");
    let e = run(
        &ffmpeg_path().unwrap(),
        &[OsString::from("-i"), nope.into_os_string()],
        RunOpts::default(),
    )
    .await;
    assert!(matches!(e, Err(MediaError::Failed { .. })), "{e:?}");
}

#[tokio::test]
async fn detect_encoders_picks_an_allowed_encoder() {
    require_ffmpeg!();
    let e = detect_encoders().await.unwrap();
    assert!(
        H264_CANDIDATES.contains(&pick_h264(&e)),
        "picked {:?}",
        e.h264
    );
    assert!(e.available.iter().any(|a| a == &e.h264));
    assert!(!e.available.iter().any(|a| a == "libx264" || a == "libx265"));
    eprintln!(
        "detected encoder: {} (available: {:?})",
        e.h264, e.available
    );
}

/// A graphics card's encoder refuses very small pictures ("Frame Dimension less than the minimum supported value").
#[tokio::test]
async fn a_picture_of_any_size_has_an_encoder_that_makes_it() {
    require_ffmpeg!();
    for (w, h) in [(64, 36), (100, 100), (640, 40), (640, 360)] {
        let enc = ovs_media::h264_for(w, h).await.unwrap();
        let size = format!("color=c=red:s={w}x{h}:r=30:d=0.2");
        let made = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
            .args(["-v", "error", "-f", "lavfi", "-i", &size, "-c:v", &enc])
            .args(["-f", "null", "-"])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&made.stderr);
        assert!(made.status.success(), "{w}x{h} with {enc}: {said}");
    }
}

#[tokio::test]
async fn makes_a_540p_cfr_proxy_from_a_korean_space_path() {
    require_ffmpeg!();
    let fx = fixtures().await;
    let dest = out_dir("proxy").join("프록시 폴더").join("clip proxy.mp4");
    let fracs = Arc::new(Mutex::new(Vec::<f64>::new()));
    let sink = fracs.clone();
    let mut opts = ProxyOpts::new(30.0);
    opts.on_progress = Some(Box::new(move |f| sink.lock().unwrap().push(f)));
    make_proxy(&fx.korean_clip(), &dest, opts).await.unwrap();
    let p = probe(&dest).await.unwrap();
    assert_eq!(
        (p.height, p.fps, p.vfr, p.has_audio),
        (Some(540), Some(30.0), false, true)
    );
    assert!(!fracs.lock().unwrap().is_empty());
}

/// While a model holds the graphics card a proxy is made on the processor: the same picture, rate and sound.
#[tokio::test]
async fn a_proxy_made_on_the_processor_is_like_the_others() {
    require_ffmpeg!();
    let fx = fixtures().await;
    let ext = ovs_media::proxy_ext(false, true).await;
    let dest = out_dir("processor").join(format!("p.{ext}"));
    let mut opts = ProxyOpts::new(30.0);
    opts.processor = Some(2);
    make_proxy(&fx.korean_clip(), &dest, opts).await.unwrap();
    let p = probe(&dest).await.unwrap();
    assert_eq!(
        (p.height, p.fps, p.has_audio),
        (Some(540), Some(30.0), true)
    );
}

/// A phone clip stores its picture on its side with a rotation flag; the proxy must stand upright like the source
/// plays (ffmpeg does not rotate frames that stay on the GPU, so such a clip takes the CPU path).
#[tokio::test]
async fn a_rotated_clip_keeps_its_rotation_in_the_proxy() {
    require_ffmpeg!();
    let fx = fixtures().await;
    let src = out_dir("rotated 원본").join("세로 rotated.mp4");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    let (bars, s) = (
        fx.bars().to_str().unwrap().to_owned(),
        src.to_str().unwrap().to_owned(),
    );
    ff(&["-display_rotation", "90", "-i", &bars, "-c", "copy", &s]).await;
    let dest = out_dir("rotated").join("p.mp4");
    make_proxy(&src, &dest, ProxyOpts::new(30.0)).await.unwrap();
    let p = probe(&dest).await.unwrap();
    assert_eq!((p.width, p.height), (Some(304), Some(540)));
}

/// ProRes has no NVDEC decoder: on an NVIDIA machine the GPU attempt fails and the proxy is made on the CPU.
#[tokio::test]
async fn a_codec_the_gpu_cannot_decode_still_gets_a_proxy() {
    require_ffmpeg!();
    let src = out_dir("prores 원본").join("프로레스 prores.mov");
    std::fs::create_dir_all(src.parent().unwrap()).unwrap();
    let s = src.to_str().unwrap().to_owned();
    ff(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x240:rate=30:duration=1",
        "-c:v",
        "prores_ks",
        &s,
    ])
    .await;
    let dest = out_dir("prores").join("p.mp4");
    let mut opts = ProxyOpts::new(30.0);
    opts.height = Some(240);
    make_proxy(&src, &dest, opts).await.unwrap();
    let p = probe(&dest).await.unwrap();
    assert_eq!((p.height, p.fps), (Some(240), Some(30.0)));
}

#[tokio::test]
async fn leaves_no_dest_file_when_a_proxy_run_is_aborted() {
    require_ffmpeg!();
    let fx = fixtures().await;
    let dest = out_dir("aborted").join("p.mp4");
    let token = CancellationToken::new();
    token.cancel();
    let mut opts = ProxyOpts::new(30.0);
    opts.cancel = Some(token);
    assert!(make_proxy(&fx.bars(), &dest, opts).await.is_err());
    assert!(!dest.exists());
    let left: Vec<_> = std::fs::read_dir(dest.parent().unwrap())
        .map(|d| d.map(|e| e.unwrap().file_name()).collect())
        .unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
}

#[tokio::test]
async fn makes_a_thumbnail_sheet_with_a_tile_count() {
    require_ffmpeg!();
    let fx = fixtures().await;
    let dest = out_dir("thumbs").join("내 썸네일").join("thumbs.jpg");
    make_thumbs(
        &fx.bars(),
        &dest,
        ThumbOpts {
            every_sec: Some(0.4),
            width: Some(160),
        },
    )
    .await
    .unwrap();
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dest.with_extension("json")).unwrap()).unwrap();
    assert_eq!(meta["count"], 5);
    assert_eq!(meta["sheets"], serde_json::json!(["thumbs.jpg"]));
    assert_eq!(meta["everySec"], 0.4);
    assert_eq!(meta["tileWidth"], 160);
    assert_eq!(meta["tileHeight"], 90);
    assert!(dest.exists());
}

/// A phone's video is stored on its side: its tiles have the shape it is shown in.
#[tokio::test]
async fn the_tiles_of_a_turned_video_are_upright() {
    require_ffmpeg!();
    let dir = out_dir("turned thumbs");
    std::fs::create_dir_all(&dir).unwrap();
    let (side, src) = (dir.join("side.mp4"), dir.join("세로.mp4"));
    let picture = "color=white:s=320x180:r=30:d=1";
    let coder = ["-c:v", "mpeg4", side.to_str().unwrap()];
    ff(&[&["-y", "-f", "lavfi", "-i", picture], &coder[..]].concat()).await;
    let (from, to) = (side.to_str().unwrap(), src.to_str().unwrap());
    ff(&[
        "-y",
        "-display_rotation",
        "90",
        "-i",
        from,
        "-c",
        "copy",
        to,
    ])
    .await;
    let dest = dir.join("sheet.jpg");
    make_thumbs(&src, &dest, ThumbOpts::default())
        .await
        .unwrap();
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dest.with_extension("json")).unwrap()).unwrap();
    assert_eq!(
        (&meta["tileWidth"], &meta["tileHeight"]),
        (&160.into(), &284.into())
    );
}

/// A file joined from parts with different colour tags: ffmpeg started the sheet over at the change, and the tiles
/// before it were lost.
#[tokio::test]
async fn a_colour_tag_that_changes_part_way_keeps_every_tile() {
    let dir = out_dir("retagged");
    std::fs::create_dir_all(&dir).unwrap();
    let src = retagged(&dir).await;
    let dest = dir.join("sheet.jpg");
    let opts = ThumbOpts {
        every_sec: Some(1.0),
        width: Some(160),
    };
    make_thumbs(&src, &dest, opts).await.unwrap();
    // The first part (2 s) is white, the second dark grey.
    let raw = dir.join("sheet.gray");
    ff(&[
        "-y",
        "-i",
        dest.to_str().unwrap(),
        "-f",
        "rawvideo",
        "-pix_fmt",
        "gray",
        raw.to_str().unwrap(),
    ])
    .await;
    let px = std::fs::read(&raw).unwrap();
    // Four tiles of 160×90 in a row, one a second.
    assert_eq!(px.len(), 640 * 90);
    let tiles: Vec<bool> = (0..4).map(|t| px[45 * 640 + t * 160 + 80] > 128).collect();
    assert_eq!(tiles, [true, true, false, false]);
    // And the proxy has every frame.
    let proxy = dir.join("proxy.mp4");
    make_proxy(&src, &proxy, ProxyOpts::new(30.0))
        .await
        .unwrap();
    assert_eq!(frame_count(&proxy).await.unwrap(), 120);
}

/// A file joined from two parts of other sizes, every frame 8 lighter than the one before: a VP9 proxy (where nothing
/// makes H.264, and of a picture with transparency) shows each frame once, in its place.
#[tokio::test]
async fn a_size_that_changes_part_way_keeps_every_frame_of_a_vp9_proxy() {
    let dir = out_dir("resized");
    std::fs::create_dir_all(&dir).unwrap();
    let at = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let mut joined = Vec::new();
    for (size, from) in [("320x180", 0), ("160x90", 12)] {
        let part = at(&format!("{size}.mjpeg"));
        let grey = format!(
            "color=gray:s={size}:r=30,format=gray,geq=lum='16+(N+{from})*8',format=yuvj420p"
        );
        ff(&[
            "-y",
            "-f",
            "lavfi",
            "-i",
            &grey,
            "-frames:v",
            "12",
            "-c:v",
            "mjpeg",
            "-q:v",
            "2",
            "-f",
            "rawvideo",
            &part,
        ])
        .await;
        joined.extend(std::fs::read(&part).unwrap());
    }
    std::fs::write(at("joined.mjpeg"), joined).unwrap();
    let times = "setts=ts=N/(30*TB):duration=1/(30*TB)";
    let src = at("두 크기.mkv");
    ff(&[
        "-y",
        "-f",
        "mjpeg",
        "-framerate",
        "30",
        "-i",
        &at("joined.mjpeg"),
        "-c",
        "copy",
        "-bsf:v",
        times,
        &src,
    ])
    .await;
    let mut opts = ProxyOpts::new(30.0);
    opts.height = Some(90);
    make_proxy(Path::new(&src), Path::new(&at("p.webm")), opts)
        .await
        .unwrap();
    let raw = at("p.gray");
    let one = "crop=2:2:20:20,scale=1:1,format=gray";
    ff(&[
        "-y",
        "-i",
        &at("p.webm"),
        "-vf",
        one,
        "-f",
        "rawvideo",
        &raw,
    ])
    .await;
    let shown = std::fs::read(&raw).unwrap();
    let steps: Vec<i32> = shown
        .windows(2)
        .map(|w| i32::from(w[1]) - i32::from(w[0]))
        .collect();
    assert_eq!(shown.len(), 24, "{shown:?}");
    assert!(steps.iter().all(|s| (5..=11).contains(s)), "{shown:?}");
}

/// 60 white frames, then 60 dark grey ones (30 fps) tagged with another colour matrix, joined without re-encoding.
pub(crate) async fn retagged(dir: &Path) -> PathBuf {
    let enc = detect_encoders().await.unwrap().h264;
    let mut joined = Vec::new();
    for (color, tag) in [("white", "2"), ("0x202020", "6")] {
        let part = dir.join(format!("{color}.h264"));
        let src = format!("color=c={color}:s=320x180:r=30");
        let tags = format!(
            "h264_metadata=colour_primaries={tag}:transfer_characteristics={tag}:matrix_coefficients={tag}"
        );
        ff(&[
            "-y",
            "-f",
            "lavfi",
            "-i",
            &src,
            "-frames:v",
            "60",
            "-c:v",
            &enc,
            "-bf",
            "0",
            "-b:v",
            "1M",
            "-pix_fmt",
            "yuv420p",
            "-bsf:v",
            &tags,
            // The stream as it is: OVS's own ffmpeg has no writer for bare .h264 files.
            "-f",
            "rawvideo",
            part.to_str().unwrap(),
        ])
        .await;
        joined.extend(std::fs::read(&part).unwrap());
    }
    let raw = dir.join("joined.h264");
    std::fs::write(&raw, joined).unwrap();
    let out = dir.join("retagged 이음.mp4");
    ff(&[
        "-y",
        "-framerate",
        "30",
        "-i",
        raw.to_str().unwrap(),
        "-c",
        "copy",
        // Every frame's time said here: raw H.264 has none, and what is guessed differs by encoder.
        "-bsf:v",
        "setts=ts=N/(30*TB):duration=1/(30*TB)",
        out.to_str().unwrap(),
    ])
    .await;
    out
}

#[tokio::test]
async fn makes_a_one_tile_thumbnail_of_a_picture_and_keeps_its_alpha() {
    require_ffmpeg!();
    // A tall picture with alpha, as a generated cut-out would be.
    let pic = out_dir("picture 원본").join("세로 그림.png");
    std::fs::create_dir_all(pic.parent().unwrap()).unwrap();
    ff(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=red@0.5:s=600x1200,format=rgba",
        "-frames:v",
        "1",
        pic.to_str().unwrap(),
    ])
    .await;
    let dest = out_dir("picture thumbs").join("그림.png");
    make_thumbs(&pic, &dest, ThumbOpts::default())
        .await
        .unwrap();
    let meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dest.with_extension("json")).unwrap()).unwrap();
    assert_eq!(meta["count"], 1);
    assert_eq!(meta["cols"], 1);
    assert_eq!(meta["sheets"], serde_json::json!(["그림.png"]));
    assert_eq!(meta["tileWidth"], 160);
    assert_eq!(meta["tileHeight"], 320);
    let png = std::fs::read(&dest).unwrap();
    assert_eq!(&png[1..4], b"PNG");
    // IHDR: width, height, then colour type 6 (RGBA): the cut-out stays see-through.
    assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 160);
    assert_eq!(u32::from_be_bytes(png[20..24].try_into().unwrap()), 320);
    assert_eq!(png[25], 6);
}

#[tokio::test]
async fn makes_a_waveform_of_about_100_peaks_per_second() {
    require_ffmpeg!();
    let fx = fixtures().await;
    let dest = out_dir("wave").join("wave.json");
    make_waveform(&fx.tone(), &dest).await.unwrap();
    let w: serde_json::Value = serde_json::from_slice(&std::fs::read(&dest).unwrap()).unwrap();
    assert_eq!(w["rate"], 100);
    let peaks: Vec<f64> = w["peaks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_f64().unwrap())
        .collect();
    assert!((peaks.len() as i64 - 300).abs() <= 2, "{}", peaks.len());
    assert!(peaks.iter().copied().fold(f64::INFINITY, f64::min) > 0.3);
    assert!(peaks.iter().copied().fold(0.0, f64::max) <= 1.0);
    // no stray temp/raw files beside the output
    assert_eq!(
        std::fs::read_dir(dest.parent().unwrap()).unwrap().count(),
        1
    );
}

// ---- mid-encode cancellation (deterministic: a long source, wait for the temp file, then cancel) ----

fn slow_src(fx: &Fixtures) -> PathBuf {
    fx.dir.join("long-600s.mp4")
}

fn parts_in(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|d| {
            d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// Polls until ffmpeg has created its `.part-*` temp file in `dir` (so the encode is really running).
async fn wait_for_part(dir: &Path) {
    for _ in 0..400 {
        if parts_in(dir).iter().any(|n| n.contains(".part-")) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("no .part-* temp file appeared in {dir:?}");
}

/// Retries for ~2 s: TerminateProcess is asynchronous, so the temp file may be briefly locked.
async fn assert_dir_empty_soon(dir: &Path) {
    let mut left = parts_in(dir);
    for _ in 0..40 {
        if left.is_empty() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        left = parts_in(dir);
    }
    panic!("stray files left in {dir:?}: {left:?}");
}

#[tokio::test]
async fn leaves_no_temp_file_when_a_proxy_run_is_dropped_midway() {
    require_ffmpeg!();
    let fx = fixtures().await;
    let dest = out_dir("dropped").join("p.mp4");
    let dir = dest.parent().unwrap().to_path_buf();
    detect_encoders().await.unwrap();
    let src = slow_src(fx);
    let mut fut = Box::pin(make_proxy(&src, &dest, ProxyOpts::new(30.0)));
    // Drive the future until the temp file exists; it must not finish (the source is long).
    let waiter = wait_for_part(&dir);
    tokio::pin!(waiter);
    tokio::select! {
        r = &mut fut => panic!("proxy finished before it could be dropped: {r:?}"),
        () = &mut waiter => {},
    }
    drop(fut); // a cancelled job task: kill_on_drop + the temp guard must clean up
    assert!(!dest.exists());
    assert_dir_empty_soon(&dir).await;
}

#[tokio::test]
async fn cancelling_a_running_proxy_returns_cancelled_and_cleans_up() {
    require_ffmpeg!();
    let fx = fixtures().await;
    let dest = out_dir("cancel-mid").join("p.mp4");
    let dir = dest.parent().unwrap().to_path_buf();
    detect_encoders().await.unwrap();
    let token = CancellationToken::new();
    let mut opts = ProxyOpts::new(30.0);
    opts.cancel = Some(token.clone());
    let src = slow_src(fx);
    let d2 = dest.clone();
    let task = tokio::spawn(async move { make_proxy(&src, &d2, opts).await });
    wait_for_part(&dir).await;
    token.cancel();
    let r = task.await.unwrap();
    assert!(matches!(r, Err(MediaError::Cancelled)), "{r:?}");
    assert!(!dest.exists());
    assert_dir_empty_soon(&dir).await;
}

// --- transparency (VFX spec) ----------------------------------------------------------------------------

#[tokio::test]
async fn probe_reads_alpha() {
    require_ffmpeg!();
    let fx = fixtures().await;
    assert!(probe(&fx.alpha()).await.unwrap().alpha);
    assert!(!probe(&fx.bars()).await.unwrap().alpha);
}

#[tokio::test]
async fn alpha_source_gets_alpha_proxy() {
    require_ffmpeg!();
    let dest = out_dir("alpha proxy").join("a proxy.webm");
    let fx = fixtures().await;
    make_proxy(&fx.alpha(), &dest, ProxyOpts::new(30.0))
        .await
        .unwrap();
    let p = probe(&dest).await.unwrap();
    assert!(p.alpha, "the proxy keeps transparency");
    assert_eq!(p.fps, Some(30.0));
}

#[test]
fn final_name_drops_the_rec_marker() {
    assert_eq!(final_name("screen.rec.mkv"), "screen.mkv");
    assert_eq!(final_name("mic.rec.webm"), "mic.webm");
    assert_eq!(final_name("plain.webm"), "plain.webm");
}

#[tokio::test]
async fn remux_makes_a_streamed_webm_seekable_with_its_duration() {
    require_ffmpeg!();
    let dir = std::env::temp_dir()
        .join(format!("ovs-media-remux-{}", std::process::id()))
        .join("녹화 테스트");
    tokio::fs::create_dir_all(&dir).await.unwrap();
    let raw = dir.join("screen.rec.webm");
    // Written to a pipe, like MediaRecorder: no duration, no cues.
    let out = std::process::Command::new(ffmpeg_path().unwrap())
        .args(["-y", "-hide_banner", "-loglevel", "error"])
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x240:rate=30:duration=2",
        ])
        .args([
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=2",
        ])
        .args(["-c:v", "libvpx"])
        .args(OPUS_ARGS)
        .args(["-f", "webm", "pipe:1"])
        .output()
        .expect("spawn ffmpeg");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    tokio::fs::write(&raw, &out.stdout).await.unwrap();

    let dest = dir.join(final_name("screen.rec.webm"));
    remux(&raw, &dest).await.unwrap();

    let p = probe(&dest).await.unwrap();
    assert!(
        (p.duration_sec - 2.0).abs() < 0.1,
        "duration {}",
        p.duration_sec
    );
    assert!(p.has_audio);
    assert_eq!(p.kind, MediaKind::Video);
}

/// The names in a folder, sorted.
fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[tokio::test]
async fn a_failed_remux_leaves_the_raw_file_and_no_output() {
    require_ffmpeg!();
    let dir = std::env::temp_dir()
        .join(format!("ovs-media-remux-bad-{}", std::process::id()))
        .join("녹화 테스트");
    let _ = tokio::fs::remove_dir_all(&dir).await;
    tokio::fs::create_dir_all(&dir).await.unwrap();
    // Readable Matroska whose codec WebM cannot hold: ffmpeg opens the output, then fails writing it.
    let out = std::process::Command::new(ffmpeg_path().unwrap())
        .args(["-y", "-hide_banner", "-loglevel", "error"])
        .args([
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=160x120:rate=30:duration=1",
        ])
        .args(["-c:v", "mpeg4", "-f", "matroska", "pipe:1"])
        .output()
        .expect("spawn ffmpeg");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let raw = dir.join("screen.rec.webm");
    tokio::fs::write(&raw, &out.stdout).await.unwrap();
    let dest = dir.join(final_name("screen.rec.webm"));
    // An earlier, good file at the destination is not touched by a failed remux.
    tokio::fs::write(&dest, b"earlier").await.unwrap();
    assert!(remux(&raw, &dest).await.is_err());
    assert_eq!(tokio::fs::read(&dest).await.unwrap(), b"earlier");
    // Not media at all fails too.
    let junk = dir.join("mic.rec.webm");
    tokio::fs::write(&junk, b"not a recording at all")
        .await
        .unwrap();
    assert!(remux(&junk, &dir.join("mic.webm")).await.is_err());
    // The raw files stay, and no temp file is left beside them.
    assert_eq!(
        names_in(&dir),
        ["mic.rec.webm", "screen.rec.webm", "screen.webm"]
    );
    assert_eq!(tokio::fs::read(&raw).await.unwrap(), out.stdout);
}
