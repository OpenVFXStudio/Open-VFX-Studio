//! What a render is saved as (pro editor stage 6): the arguments of every encoder, those of a graphics card as
//! text, and each format rendered and read back (H.265 where a card makes it).
use ovs_project::{
    Asset, AssetKind, Blend, ClipItem, CreateProjectOpts, DEFAULT_TRANSFORM, Item, Keyed, State,
    create_project,
};
use ovs_render::compose::formats::{audio_code, gif_filters, gif_fps, video_code};
use ovs_render::scene::CancellationToken;
use ovs_render::{
    Format, GraphOptions, Only, PRESETS, Preset, Quality, Range, RenderOutput, TimelineRenderReq,
    build_graph, build_graph_on, preset, render_timeline, saved_as, sized,
};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::mpsc;

fn as_format(f: Format, alpha: bool, q: Quality, w: u32, h: u32) -> Preset {
    let mut p = sized(
        &saved_as(preset("youtube").unwrap(), f, alpha),
        None,
        w,
        h,
        q,
    );
    (p.width, p.height) = (w, h);
    p
}
fn args(f: Format, enc: &str, q: Quality) -> String {
    let c = video_code(&as_format(f, false, q, 1920, 1080), enc).unwrap();
    c.args.join(" ")
}

#[test]
fn h264_is_what_it_was() {
    for p in &PRESETS {
        assert_eq!((p.format, p.alpha), (Format::H264, false));
        for enc in [
            "h264_videotoolbox",
            "h264_nvenc",
            "h264_qsv",
            "h264_amf",
            "h264_mf",
            "libopenh264",
        ] {
            let c = video_code(p, enc).unwrap();
            assert_eq!(c.args, p.video_args(enc).unwrap());
        }
        assert_eq!(
            audio_code(p),
            (
                "audio.m4a",
                p.audio_args.iter().map(|s| s.to_string()).collect()
            )
        );
    }
    assert_eq!(
        Format::H264.named(Path::new("a/b.mkv")),
        Path::new("a/b.mkv")
    );
}

#[test]
fn h265_arguments_for_every_encoder() {
    let s = Quality::Standard;
    assert_eq!(
        args(Format::H265, "hevc_nvenc", s),
        "-c:v hevc_nvenc -preset p5 -rc vbr -cq 23 -b:v 0 -pix_fmt yuv420p -tag:v hvc1"
    );
    assert_eq!(
        args(Format::H265, "hevc_qsv", Quality::High),
        "-c:v hevc_qsv -global_quality 19 -pix_fmt nv12 -tag:v hvc1"
    );
    assert_eq!(
        args(Format::H265, "hevc_amf", Quality::Small),
        "-c:v hevc_amf -quality quality -rc cqp -qp_i 28 -qp_p 28 -pix_fmt yuv420p -tag:v hvc1"
    );
    for (q, n) in [
        (Quality::Small, 45),
        (Quality::Standard, 60),
        (Quality::High, 70),
    ] {
        assert_eq!(
            args(Format::H265, "hevc_videotoolbox", q),
            format!("-c:v hevc_videotoolbox -q:v {n} -g 60 -pix_fmt yuv420p -tag:v hvc1")
        );
    }
    for enc in ["libx265", "libkvazaar", "h264_nvenc", ""] {
        assert!(video_code(&as_format(Format::H265, false, s, 1920, 1080), enc).is_err());
    }
}

#[test]
fn prores_profiles_and_transparency() {
    for (q, n) in [
        (Quality::Small, 1),
        (Quality::Standard, 2),
        (Quality::High, 3),
    ] {
        assert_eq!(
            args(Format::ProRes, "", q),
            format!("-c:v prores_ks -profile:v {n} -vendor apl0 -pix_fmt yuv422p10le")
        );
    }
    let c = video_code(
        &as_format(Format::ProRes, true, Quality::Small, 1920, 1080),
        "",
    )
    .unwrap();
    assert!(
        c.args
            .join(" ")
            .contains("-profile:v 4 -vendor apl0 -pix_fmt yuva444p10le")
    );
    assert!(
        !saved_as(&PRESETS[0], Format::H265, true).alpha,
        "H.265 has none"
    );
}

#[test]
fn sound_and_gif_settings() {
    let (file, a) = audio_code(&as_format(Format::ProRes, false, Quality::High, 16, 16));
    assert_eq!((file, a[1].as_str()), ("audio.wav", "pcm_s24le"));
    let (file, a) = audio_code(&as_format(Format::M4a, false, Quality::Small, 16, 16));
    assert_eq!(
        (file, a.join(" ").as_str()),
        ("audio.m4a", "-c:a aac -b:a 128k -ar 48000")
    );
    assert_eq!(
        gif_fps(Quality::High, 24.0),
        24.0,
        "never more than the video's own"
    );
    assert_eq!(gif_fps(Quality::Standard, 30.0), 15.0);
    let (choose, draw) = gif_filters(&as_format(Format::Gif, true, Quality::Small, 16, 16), 30.0);
    assert!(
        choose.ends_with("reserve_transparent=1") && choose.starts_with("fps=10,"),
        "{choose}"
    );
    assert!(
        draw.contains("bayer") && draw.ends_with("alpha_threshold=128"),
        "{draw}"
    );
    // Both see the picture's own colours, not ones rounded down.
    for f in [&choose, &draw] {
        assert!(f.contains(ovs_render::compose::matrix::READ), "{f}");
    }
}

#[test]
fn a_file_gets_the_formats_ending() {
    let named = |f: Format, p: &str| f.named(Path::new(p)).to_string_lossy().replace('\\', "/");
    assert_eq!(named(Format::ProRes, "a/out.mp4"), "a/out.mov");
    assert_eq!(named(Format::Wav, "a/out.WAV"), "a/out.WAV");
    assert_eq!(named(Format::Gif, "a/v1.2 cut"), "a/v1.2 cut.gif");
    assert_eq!(named(Format::H265, "a/out.mp4"), "a/out.mp4");
}

/// A GIF is small unless a size is asked for; every other format has its preset's size.
#[test]
fn a_gif_is_480_high_when_no_size_is_given() {
    let g = saved_as(preset("youtube").unwrap(), Format::Gif, false);
    let p = sized(&g, None, 1080, 1920, Quality::Standard);
    assert_eq!((p.width, p.height), (480, 854));
    let p = sized(&g, Some(720), 1920, 1080, Quality::Standard);
    assert_eq!((p.width, p.height), (1280, 720));
}

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const W: i64 = 320;
const H: i64 = 180;

fn asset(id: &str, path: &Path, kind: AssetKind) -> Asset {
    Asset {
        id: id.into(),
        path: path.to_string_lossy().into_owned(),
        kind,
        duration_frames: 90,
        src_fps: Some(30.0),
        width: Some(640.0),
        height: Some(360.0),
        has_audio: kind == AssetKind::Audio,
        vfr: false,
        proxy: None,
        missing: None,
        meta: Map::new(),
        role: None,
        of: None,
        mask_from_sec: None,
        mask_to_sec: None,
        alpha: None,
        marks: None,
    }
}

fn clip(id: &str, asset: &str, scale: f64) -> ClipItem {
    let mut transform = DEFAULT_TRANSFORM;
    transform.scale = Keyed::Num(scale);
    ClipItem {
        id: id.into(),
        start: 0,
        version: 1,
        asset: asset.into(),
        r#in: 0,
        out: 45,
        volume_db: Keyed::Num(0.0),
        transform,
        color: None,
        effects: None,
        mask: None,
        chroma: None,
        steady: None,
        shapes: None,
        audio: None,
        linked_to: None,
        link: None,
        speed: None,
        speed_from: None,
        speed_cut: None,
        smooth: None,
        duration: None,
        transition: None,
        fade_in: None,
        fade_out: None,
        sound_fade_in: None,
        sound_fade_out: None,
        sound: None,
        beats: None,
    }
}

/// 1.5 s: bars at half size in the middle of the frame, and a tone.
fn project(dir: &Path) -> (State, String) {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
    let (mut p, mut seq) = create_project(
        "t",
        CreateProjectOpts {
            fps: Some(30.0),
            width: Some(W),
            height: Some(H),
        },
    );
    for (id, file, kind) in [
        ("v", "bars-5s.mp4", AssetKind::Video),
        ("a", "tone-3s.wav", AssetKind::Audio),
    ] {
        std::fs::copy(fixtures.join(file), dir.join(file)).unwrap();
        p.assets.insert(id.into(), asset(id, Path::new(file), kind));
    }
    seq.tracks[0].items.push(Item::Clip(clip("c", "v", 0.5)));
    seq.tracks[1].items.push(Item::Clip(clip("m", "a", 1.0)));
    // The same one each time, as a project rendered again.
    seq.id = "s".into();
    p.main_sequence = "s".into();
    p.sequence_ids = vec!["s".into()];
    (State::new(p, vec![seq]), "s".into())
}

async fn render(dir: &Path, p: Preset, out: &str) -> RenderOutput {
    let (state, seq_id) = project(dir);
    render_timeline(TimelineRenderReq {
        project_dir: dir.to_path_buf(),
        state: Arc::new(state),
        seq_id,
        preset: p,
        out_file: dir.join(out),
        // Two chunks, so what joins them is tested as well.
        chunk_sec: Some(1.0),
        cancel: CancellationToken::new(),
        progress: mpsc::channel(1).0,
        runtime_js: ovs_render::scene::scene_runtime_path(),
        range: None,
    })
    .await
    .unwrap()
}

fn tool(which: &Path, args: &[&str]) -> std::process::Output {
    let o = std::process::Command::new(which)
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    o
}

/// The streams of a file, `{video, audio}`, as ffprobe tells them.
fn streams(file: &Path) -> (Value, Value) {
    let o = tool(
        &ovs_media::ffprobe_path().unwrap(),
        &[
            "-v",
            "error",
            "-show_streams",
            "-show_format",
            "-count_frames",
            "-of",
            "json",
            &file.to_string_lossy(),
        ],
    );
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    let of = |k: &str| {
        v["streams"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["codec_type"] == k)
            .cloned()
            .unwrap_or(Value::Null)
    };
    (of("video"), of("audio"))
}

/// One frame's pixel at `x`, `y`, as RGBA.
fn pixel(file: &Path, x: u32, y: u32) -> [u8; 4] {
    let vf = format!("format=rgba,crop=1:1:{x}:{y}");
    let o = tool(
        &ovs_media::ffmpeg_path().unwrap(),
        &[
            "-v",
            "error",
            "-i",
            &file.to_string_lossy(),
            "-vf",
            &vf,
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-",
        ],
    );
    o.stdout[..4].try_into().unwrap()
}

fn dir(name: &str) -> Dir {
    let d = std::env::temp_dir().join(format!("ovs-formats-{name}-한글 {:08x}", fastrand::u32(..)));
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

fn at_project(f: Format, alpha: bool) -> Preset {
    sized(
        &saved_as(preset("youtube").unwrap(), f, alpha),
        Some(H as u32),
        W as u32,
        H as u32,
        Quality::Standard,
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn prores_has_pcm_sound_and_can_keep_the_background_clear() {
    let d = dir("prores");
    let out = render(&d.0, at_project(Format::ProRes, false), "a.mov").await;
    let (v, a) = streams(&out.out_file);
    assert_eq!(
        (&v["codec_name"], &v["pix_fmt"]),
        (&"prores".into(), &"yuv422p10le".into())
    );
    assert_eq!(
        (&v["nb_read_frames"], &a["codec_name"]),
        (&"45".into(), &"pcm_s24le".into())
    );
    assert_eq!(pixel(&out.out_file, 2, 2)[3], 255);
    let out = render(&d.0, at_project(Format::ProRes, true), "b.mov").await;
    let (v, _) = streams(&out.out_file);
    assert_eq!(v["profile"], "4444");
    assert_eq!(
        pixel(&out.out_file, 2, 2)[3],
        0,
        "nothing is drawn in the corner"
    );
    assert!(pixel(&out.out_file, 160, 90)[3] > 250, "the clip is solid");
}

/// Only where a graphics card makes it (the runs with the card); elsewhere the export is refused before it starts.
#[tokio::test(flavor = "multi_thread")]
async fn h265_joins_its_parts_and_shows_the_same_picture() {
    let (w, h) = (W as u32, H as u32);
    let Ok(enc) = ovs_media::hevc_for(w, h).await else {
        eprintln!("no card here makes H.265: nothing tested");
        return;
    };
    let d = dir("h265");
    let new = render(&d.0, at_project(Format::H265, false), "a.mp4").await;
    let (v, a) = streams(&new.out_file);
    assert_eq!(
        (&v["codec_name"], &v["codec_tag_string"], &v["pix_fmt"]),
        (&"hevc".into(), &"hvc1".into(), &"yuv420p".into()),
        "{enc}"
    );
    assert_eq!((&v["width"], &v["height"]), (&W.into(), &H.into()));
    assert_eq!(
        (&v["nb_read_frames"], &a["codec_name"]),
        (&"45".into(), &"aac".into())
    );
    let old = render(&d.0, at_project(Format::H264, false), "b.mp4").await;
    for (x, y) in [(2, 2), (100, 90), (160, 90), (220, 90)] {
        let (n, o) = (pixel(&new.out_file, x, y), pixel(&old.out_file, x, y));
        let off = n.iter().zip(o).map(|(a, b)| a.abs_diff(b)).max();
        assert!(off < Some(12), "{x},{y}: {n:?} and {o:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gif_moves_loops_has_no_sound_and_can_be_clear() {
    let d = dir("gif");
    let out = render(&d.0, at_project(Format::Gif, false), "a.gif").await;
    let (v, a) = streams(&out.out_file);
    assert_eq!(
        (&v["codec_name"], &v["width"], &v["height"]),
        (&"gif".into(), &320.into(), &180.into())
    );
    let n: i64 = v["nb_read_frames"].as_str().unwrap().parse().unwrap();
    assert!((22..=23).contains(&n), "1.5 s at 15 a second: {n}");
    assert!(a.is_null());
    let bytes = std::fs::read(&out.out_file).unwrap();
    assert!(
        bytes.windows(11).any(|w| w == b"NETSCAPE2.0"),
        "it plays again and again"
    );
    assert_eq!(pixel(&out.out_file, 2, 2)[3], 255);
    let out = render(&d.0, at_project(Format::Gif, true), "b.gif").await;
    assert_eq!(pixel(&out.out_file, 2, 2)[3], 0);
    assert_eq!(pixel(&out.out_file, 160, 90)[3], 255);
}

#[tokio::test(flavor = "multi_thread")]
async fn sound_only_draws_no_picture() {
    let d = dir("sound");
    let out = render(&d.0, at_project(Format::Wav, false), "a.wav").await;
    let (v, a) = streams(&out.out_file);
    assert!(v.is_null());
    assert_eq!(
        (&a["codec_name"], &a["sample_rate"]),
        (&"pcm_s24le".into(), &"48000".into())
    );
    assert!((a["duration"].as_str().unwrap().parse::<f64>().unwrap() - 1.5).abs() < 0.001);
    let made = std::fs::read_dir(d.0.join("cache/render"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(!made.join("chunk-0001.mp4").exists());
    let out = render(&d.0, at_project(Format::M4a, false), "a.m4a").await;
    let (v, a) = streams(&out.out_file);
    assert_eq!((v, &a["codec_name"]), (Value::Null, &"aac".into()));
}

/// With nothing asked for, the graph is the one it was; a clear one differs in its ground and never in what it draws.
#[test]
fn the_ground_is_black_unless_asked() {
    let d = dir("graph");
    let (mut state, seq) = project(&d.0);
    if let Item::Clip(c) = &mut state.sequences.get_mut(&seq).unwrap().tracks[0].items[0] {
        c.transform.blend = Some(Blend::Screen);
    }
    let range = Range { start: 0, end: 45 };
    let layers = ovs_render::resolve_timeline(&state, &seq, range, &d.0.to_string_lossy()).unwrap();
    let o = GraphOptions {
        fps: 30.0,
        width: 320.0,
        height: 180.0,
        range,
        use_proxies: false,
        scene_files: Default::default(),
        project_width: None,
        project_height: None,
        sample_rate: None,
        font_file: None,
        only: Some(Only::Video),
        alpha_files: Default::default(),
        speed_files: Default::default(),
        speed_sounds: Default::default(),
        effect_files: Default::default(),
        caption_files: Default::default(),
        readings: Default::default(),
        ducking: Default::default(),
        lut_files: Default::default(),
    };
    let black = build_graph(&layers, &o).unwrap().filter;
    assert_eq!(black, build_graph_on(&layers, &o, false).unwrap().filter);
    assert!(
        black.contains("blend=all_mode=screen") && !black.contains("yuva420p[v0]"),
        "{black}"
    );
    let clear = build_graph_on(&layers, &o, true).unwrap().filter;
    assert!(
        clear.starts_with("color=c=black@0:")
            && clear.contains("c0_mode=screen:c1_mode=screen:c2_mode=screen"),
        "{clear}"
    );
}
