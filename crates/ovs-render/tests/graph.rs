//! Ports of the `buildGraph`, presets and loudness cases of packages/render/test/graph.test.ts.
use std::collections::HashMap;

use ovs_project::{AssetKind, BlurKind, BlurRegion, DEFAULT_TRANSFORM, Keyed, Transform};
use ovs_render::compose::graph::{
    GraphOptions, Only, build_graph, build_graph_on, escape_filter_text,
};
use ovs_render::compose::presets::{PRESETS, preset};
use ovs_render::compose::resolve::{Layer, LayerKind, LayerSource, Range};

fn opts() -> GraphOptions {
    GraphOptions {
        fps: 30.0,
        width: 1920.0,
        height: 1080.0,
        range: Range { start: 0, end: 90 },
        use_proxies: false,
        scene_files: HashMap::new(),
        project_width: None,
        project_height: None,
        sample_rate: None,
        font_file: Some("C:/Windows/Fonts/malgun.ttf".into()),
        only: None,
        alpha_files: Default::default(),
        speed_files: Default::default(),
        speed_sounds: Default::default(),
        effect_files: Default::default(),
        readings: Default::default(),
        ducking: Default::default(),
        lut_files: Default::default(),
        caption_files: Default::default(),
    }
}

fn layer(kind: LayerKind, source: LayerSource) -> Layer {
    Layer {
        kind,
        z: 0,
        start: 0,
        end: 60,
        item_id: "x".into(),
        source,
        transform: DEFAULT_TRANSFORM,
        volume_db: Keyed::Num(0.0),
        mask: None,
        key_from: None,
        speed: None,
        prepared: Default::default(),
        color: None,
        effects: vec![],
        pages: vec![],
        mix: vec![],
        cut: None,
        hold: None,
        ramps: vec![],
        tone: None,
        ducks: vec![],
        chroma: None,
        steady: None,
        shapes: vec![],
    }
}

fn vsrc(file: &str, proxy: Option<&str>) -> LayerSource {
    LayerSource::File {
        file: file.into(),
        asset_id: "a1".into(),
        proxy: proxy.map(String::from),
        in_sec: 0.0,
        has_audio: true,
        asset_kind: AssetKind::Video,
    }
}

fn has(args: &[String], s: &str) -> bool {
    args.iter().any(|a| a == s)
}

#[test]
fn overlays_two_video_layers_in_z_order() {
    let mut top = layer(LayerKind::Video, vsrc("top.mp4", None));
    top.z = 1;
    top.item_id = "top".into();
    top.start = 30;
    let mut bottom = layer(LayerKind::Video, vsrc("bottom.mp4", None));
    bottom.item_id = "bottom".into();
    let g = build_graph(&[top, bottom], &opts()).unwrap();
    assert_eq!(g.filter.matches("overlay=").count(), 2);
    assert!(has(&g.inputs[0], "bottom.mp4"));
    assert!(has(&g.inputs[1], "top.mp4"));
    assert!(g.filter.contains("enable='between(n,30,59)'"));
    assert_eq!(g.video_out, "[vout]");
    assert!(g.filter.contains("[vout]"));
}

/// A layer that starts on a frame whose time has no exact decimal (2381/30 s) still shows on its first frame: the
/// window is in frames, not in seconds rounded to six places (which put 79.366667 after frame 2381 and left one black
/// frame at the start of many clips).
#[test]
fn a_layer_shows_on_its_first_and_last_frame() {
    let mut l = layer(LayerKind::Video, vsrc("clip.mp4", None));
    (l.start, l.end) = (2381, 2400);
    let mut o = opts();
    o.range = Range {
        start: 0,
        end: 2400,
    };
    let g = build_graph(&[l], &o).unwrap();
    assert!(
        g.filter.contains("enable='between(n,2381,2399)'"),
        "{}",
        g.filter
    );
    // The source is read a little past the window, so a variable-frame-rate recording that ends a hair early still
    // covers the last frame; the window cuts the rest.
    let a = &g.inputs[0];
    let t: f64 = a[a.iter().position(|x| x == "-t").unwrap() + 1]
        .parse()
        .unwrap();
    assert!(t > 19.0 / 30.0, "-t {t}");
}

#[test]
fn applies_volume_delay_and_amix_without_normalisation() {
    let mut l = layer(LayerKind::Audio, vsrc("t.wav", None));
    l.volume_db = Keyed::Num(-6.0);
    l.start = 15;
    let g = build_graph(&[l], &opts()).unwrap();
    assert!(g.filter.contains("volume=-6dB"));
    // To the sample: 15 frames at 30 fps, 48 kHz.
    assert!(g.filter.contains("adelay=delays=24000S:all=1"));
    assert!(g.filter.contains("atrim="));
    assert!(
        g.filter
            .contains("amix=inputs=2:duration=first:normalize=0[aout]")
    );
}

#[test]
fn emits_silence_when_there_are_no_layers() {
    let g = build_graph(&[], &opts()).unwrap();
    assert!(g.inputs.is_empty());
    assert!(g.filter.contains("anullsrc="));
    assert!(g.filter.contains("[aout]"));
}

#[test]
fn uses_proxies_only_when_asked_and_scene_files_by_item_id() {
    let l = layer(LayerKind::Video, vsrc("full.mp4", Some("prox.mp4")));
    let mut o = opts();
    o.use_proxies = true;
    assert!(has(
        &build_graph(std::slice::from_ref(&l), &o).unwrap().inputs[0],
        "prox.mp4"
    ));
    assert!(has(
        &build_graph(std::slice::from_ref(&l), &opts())
            .unwrap()
            .inputs[0],
        "full.mp4"
    ));
    let mut sc = layer(
        LayerKind::Video,
        LayerSource::Scene {
            scene: "a.tsx".into(),
            props: Default::default(),
            in_sec: 0.0,
            duration_frames: None,
        },
    );
    sc.item_id = "s1".into();
    let mut o = opts();
    o.scene_files.insert("s1".into(), "out.mov".into());
    assert!(has(
        &build_graph(std::slice::from_ref(&sc), &o).unwrap().inputs[0],
        "out.mov"
    ));
    assert!(build_graph(&[sc], &opts()).is_err());
}

#[test]
fn applies_transform_filters() {
    let mut l = layer(LayerKind::Video, vsrc("a.mp4", None));
    l.transform = Transform::plain(10.0, -5.0, 0.5, 90.0, 0.5);
    let f = build_graph(&[l], &opts()).unwrap().filter;
    assert!(f.contains("scale=w=960:h=540"));
    assert!(f.contains("rotate=a=1.570796"));
    assert!(f.contains("colorchannelmixer=aa=0.5"));
    assert!(f.contains("+10"));
}

#[test]
fn escapes_caption_text_and_the_font_path() {
    let l = layer(
        LayerKind::Caption,
        LayerSource::Text {
            text: "a:b 'c'".into(),
            style: "default".into(),
            look: None,
            words: None,
        },
    );
    let mut o = opts();
    o.font_file = Some("C:\\Windows\\Fonts\\malgun.ttf".into());
    let g = build_graph(&[l], &o).unwrap();
    assert!(g.filter.contains(r"text=a\\:b \\\'c\\\'"));
    assert!(g.filter.contains(r"fontfile=C\\:/Windows/Fonts/malgun.ttf"));
    // no unescaped quote directly after a non-backslash
    let bytes = g.filter.as_bytes();
    assert!(!bytes.windows(4).any(|w| w[0] != b'\\' && &w[1..] == b"'c'"));
    assert_eq!(escape_filter_text("x,y;[z]"), r"x\,y\;\[z\]");
}

/// Render options (spec 2026-12-12-render-dialog): an output height in the project's shape, and three qualities.
#[test]
fn a_preset_takes_a_size_in_the_projects_shape_and_a_quality() {
    use ovs_render::compose::presets::{Quality, sized};
    let y = preset("youtube").unwrap();
    let wide = sized(y, Some(1440), 1920, 1080, Quality::Standard);
    assert_eq!((wide.width, wide.height), (2560, 1440));
    let tall = sized(y, Some(2160), 1080, 1920, Quality::Standard);
    assert_eq!((tall.width, tall.height), (2160, 3840));
    let odd = sized(y, Some(721), 1920, 1080, Quality::Standard);
    assert_eq!((odd.width % 2, odd.height % 2), (0, 0));
    // The project's own short side gives the project's size, an odd side one pixel more (H.264 has even sides).
    for ((w, h), want) in [
        ((1280, 720), (1280, 720)),
        ((1080, 1920), (1080, 1920)),
        ((1080, 1080), (1080, 1080)),
        ((1366, 768), (1366, 768)),
        ((1000, 563), (1000, 564)),
        ((1920, 1081), (1920, 1082)),
        ((1081, 1920), (1082, 1920)),
        ((853, 480), (854, 480)),
        ((3001, 501), (3002, 502)),
    ] {
        let p = sized(y, Some(w.min(h)), w, h, Quality::Standard);
        assert_eq!((p.width, p.height), want, "{w}x{h}");
    }
    let same = sized(y, None, 1920, 1080, Quality::Standard);
    assert_eq!((same.width, same.height), (1920, 1080));
    let nv = |q| {
        sized(y, None, 1920, 1080, q)
            .video_args("h264_nvenc")
            .unwrap()
            .join(" ")
    };
    assert!(nv(Quality::Standard).contains("-cq 19"));
    assert!(nv(Quality::High).contains("-cq 15"));
    assert!(nv(Quality::Small).contains("-cq 25"));
    let amf = sized(y, None, 1920, 1080, Quality::High)
        .video_args("h264_amf")
        .unwrap()
        .join(" ");
    assert!(amf.contains("-qp_i 15 -qp_p 15"), "{amf}");
    let qsv = sized(y, None, 1920, 1080, Quality::Small)
        .video_args("h264_qsv")
        .unwrap()
        .join(" ");
    assert!(qsv.contains("-global_quality 25"), "{qsv}");
    // Windows' own encoder: a bit rate, as much for each pixel of a bigger picture.
    let mf = |short, q| {
        sized(y, short, 1920, 1080, q)
            .video_args("h264_mf")
            .unwrap()
            .join(" ")
    };
    assert!(mf(None, Quality::High).contains("-b:v 24000k"));
    assert!(mf(None, Quality::Small).contains("-b:v 8000k"));
    assert!(mf(Some(720), Quality::Small).contains("-b:v 8000k"));
    assert!(mf(Some(2160), Quality::Standard).contains("-b:v 64000k"));
    // A Mac's: a constant quality (more is better), the same at every size.
    for (short, q, n) in [
        (None, Quality::Small, 50),
        (None, Quality::Standard, 70),
        (Some(2160), Quality::Standard, 70),
        (None, Quality::High, 75),
    ] {
        let p = sized(y, short, 1920, 1080, q);
        assert_eq!(
            p.video_args("h264_videotoolbox").unwrap().join(" "),
            format!("-c:v h264_videotoolbox -q:v {n} -g 60 -pix_fmt yuv420p")
        );
    }
    assert_eq!(Quality::parse("high"), Some(Quality::High));
    assert_eq!(Quality::parse("best"), None);
}

#[test]
fn has_the_documented_presets() {
    let y = preset("youtube").unwrap();
    assert_eq!((y.width, y.height), (1920, 1080));
    let s = preset("shorts").unwrap();
    assert_eq!((s.width, s.height), (1080, 1920));
    let p = preset("preview").unwrap();
    assert_eq!((p.width, p.height), (960, 540));
    let i = preset("instagram").unwrap();
    assert_eq!((i.width, i.height), (1080, 1350));
    assert_eq!(PRESETS.len(), 4);
    assert!(
        y.video_args("h264_nvenc")
            .unwrap()
            .join(" ")
            .contains("-preset p5 -rc vbr -cq 19 -b:v 0")
    );
    assert_eq!(y.audio_args.join(" "), "-c:a aac -b:a 320k -ar 48000");
    assert!(y.video_args("libx264").is_err());
    assert!(y.video_args("").is_err());
    assert_eq!(
        y.video_args("h264_qsv").unwrap().join(" "),
        "-c:v h264_qsv -global_quality 19 -pix_fmt nv12"
    );
    assert_eq!(
        y.video_args("h264_amf").unwrap().join(" "),
        "-c:v h264_amf -quality quality -rc cqp -qp_i 19 -qp_p 19 -pix_fmt yuv420p"
    );
    assert_eq!(
        y.video_args("h264_mf").unwrap().join(" "),
        "-c:v h264_mf -b:v 16000k -g 60 -pix_fmt yuv420p"
    );
    assert!(preset("vimeo").is_none());
}

// --- VFX spec: transparency and masks --------------------------------------------------------------------

fn masked(in_sec: f64, from_sec: f64, invert: bool, feather: f64, grow: f64) -> Layer {
    let mut l = layer(LayerKind::Video, vsrc("src.mp4", None));
    if let LayerSource::File { in_sec: s, .. } = &mut l.source {
        *s = in_sec;
    }
    l.start = 30;
    l.mask = Some(ovs_render::compose::resolve::LayerMask {
        file: "mask.mkv".into(),
        asset_id: "k1".into(),
        from_sec,
        to_sec: from_sec + 10.0,
        invert,
        feather,
        grow,
    });
    l
}

#[test]
fn vp9_alpha_input_uses_libvpx() {
    let mut o = opts();
    o.alpha_files.insert("cut.webm".into());
    let g = build_graph(
        &[
            layer(LayerKind::Video, vsrc("cut.webm", None)),
            layer(LayerKind::Video, vsrc("plain.mp4", None)),
        ],
        &o,
    )
    .unwrap();
    assert_eq!(
        &g.inputs[0][..2],
        &["-c:v".to_string(), "libvpx-vp9".to_string()]
    );
    assert!(!has(&g.inputs[1], "libvpx-vp9"));
}

#[test]
fn mask_input_matches_source_timing() {
    let g = build_graph(&[masked(2.0, 1.0, false, 0.0, 0.0)], &opts()).unwrap();
    // source then mask: the mask starts where the source does, in source time (2 s − its 1 s start), both read on
    // the grid from their file's start (from 8 frames early, the lead dropped).
    assert!(has(&g.inputs[0], "src.mp4"));
    assert_eq!(
        g.inputs[1],
        ["-ss", "0.733333", "-t", "1.266667", "-i", "mask.mkv"]
            .map(String::from)
            .to_vec()
    );
    let src = g
        .filter
        .split(';')
        .find(|p| p.starts_with("[0:v]"))
        .unwrap();
    let mask = g
        .filter
        .split(';')
        .find(|p| p.starts_with("[1:v]"))
        .unwrap();
    for f in [
        "settb=1/30000,fps=30:start_time=",
        "setpts=PTS-STARTPTS+30/(30*TB)",
    ] {
        assert!(src.contains(f) && mask.contains(f), "{f}\n{src}\n{mask}");
    }
    // (The source two frames further than it is shown; the mask as long as it is.)
    assert!(src.contains("trim=start_pts=60:end_pts=92,") && mask.contains("trim=start_pts=30,"));
    assert!(g.filter.contains("alphamerge"), "{}", g.filter);
}

#[test]
fn mask_chain_order() {
    let g = build_graph(&[masked(0.0, 0.0, true, 4.0, 2.0)], &opts()).unwrap();
    assert!(
        g.filter
            .contains("format=gray,negate,dilation,dilation,gblur=sigma=2"),
        "{}",
        g.filter
    );
    let g = build_graph(&[masked(0.0, 0.0, false, 0.0, -1.0)], &opts()).unwrap();
    assert!(
        g.filter.contains("format=gray,erosion,fps=30:start_time=0"),
        "{}",
        g.filter
    );
    let g = build_graph(&[masked(0.0, 0.0, false, 0.0, 0.0)], &opts()).unwrap();
    for f in ["negate", "dilation", "erosion", "gblur"] {
        assert!(!g.filter.contains(f), "{f}: {}", g.filter);
    }
}

#[test]
fn time_before_the_mask_range_is_padded_black() {
    // The clip shows source 0.5 s on, the mask starts at 1 s: the first half second keeps nothing.
    let g = build_graph(&[masked(0.5, 1.0, false, 0.0, 0.0)], &opts()).unwrap();
    assert_eq!(
        g.inputs[1],
        ["-t", "0.5", "-i", "mask.mkv"].map(String::from).to_vec()
    );
    assert!(
        g.filter
            .contains("tpad=start_duration=0.5:stop_mode=add:stop_duration=1:color=black"),
        "{}",
        g.filter
    );
}

#[test]
fn unmasked_layers_are_unchanged() {
    let g = build_graph(&[layer(LayerKind::Video, vsrc("a.mp4", None))], &opts()).unwrap();
    assert!(!g.filter.contains("alphamerge"));
}

// --- blur items (spec 2026-12-12-hide-track-blur-area) -------------------------------------------------------

fn blur(x: f64, y: f64, w: f64, h: f64, effect: BlurKind, strength: f64) -> Layer {
    let mut l = layer(
        LayerKind::Blur,
        LayerSource::Blur {
            region: BlurRegion { x, y, w, h },
            effect,
            strength,
        },
    );
    (l.start, l.end) = (15, 45);
    l
}

#[test]
fn a_blur_layer_blurs_a_crop_of_the_picture_so_far_and_puts_it_back() {
    let base = layer(LayerKind::Video, vsrc("a.mp4", None));
    let mut b = blur(101.0, 51.0, 400.0, 80.0, BlurKind::Blur, 20.0);
    b.z = 1;
    let g = build_graph(&[base, b], &opts()).unwrap();
    assert!(
        g.filter.contains(
            // The effect also runs only in the window: a long chunk holds many blurs, and each would otherwise
            // blur its crop on every frame of the chunk.
            "[v1]split[bm1][bs1];[bs1]crop=w=402:h=82:x=100:y=50,gblur=sigma=20:steps=6:enable='between(n,15,44)'[bb1];[bm1][bb1]overlay=x=100:y=50:eof_action=pass:enable='between(n,15,44)'[v2]"
        ),
        "{}",
        g.filter
    );
    assert!(g.filter.contains("[v2]format=pix_fmts=yuv420p:color_spaces=bt709:color_ranges=tv,setparams=range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709[vout]"));
    // No input file for a blur.
    assert_eq!(g.inputs.len(), 1);
}

/// On a transparent ground an overlay that works in bands mixes up the colours where they meet (matrix.rs).
#[test]
fn overlays_on_a_transparent_ground_take_one_thread() {
    let mut under = layer(LayerKind::Video, vsrc("under.mp4", None));
    under.end = 90;
    let mut moving = keyed_x(vec![key(0, 0.0, None), key(30, 10.5, None)]);
    moving.z = 1;
    let mut b = blur(101.0, 51.0, 400.0, 80.0, BlurKind::Blur, 20.0);
    b.z = 2;
    let layers = [under, moving, b];
    // What goes onto the picture so far; the canvas of a moving clip has whole colours (`format=rgb`).
    let onto = |clear| -> Vec<bool> {
        let f = build_graph_on(&layers, &opts(), clear).unwrap().filter;
        let parts = split_unescaped(&f, ';').into_iter();
        parts
            .filter(|p| p.contains("]overlay") && !p.contains("format=rgb"))
            .map(|p| p.contains(":threads=1"))
            .collect()
    };
    assert_eq!(onto(true), [true; 3]);
    assert_eq!(onto(false), [false; 3]);
}

#[test]
fn blurs_in_a_row_take_their_crops_from_one_split() {
    // One split per blur nests each in the one before, and ffmpeg's frame requests double at every level: 16 name
    // blurs over a 56-frame clip took 11 s, 31 over two minutes. From one split they take a second or two.
    let base = layer(LayerKind::Video, vsrc("a.mp4", None));
    let mut bs: Vec<Layer> = (0..3)
        .map(|k| blur(100.0 * k as f64, 0.0, 50.0, 50.0, BlurKind::Pixelate, 10.0))
        .collect();
    for (k, b) in bs.iter_mut().enumerate() {
        b.z = 1 + k as i64;
    }
    let mut top = layer(LayerKind::Video, vsrc("b.mp4", None));
    top.z = 4;
    let mut last = blur(0.0, 500.0, 50.0, 50.0, BlurKind::Blur, 10.0);
    last.z = 5;
    let mut all = vec![base];
    all.extend(bs);
    all.extend([top, last]);
    let g = build_graph(&all, &opts()).unwrap();
    let f = &g.filter;
    assert!(f.contains("[v1]split=4[bm1][bs1_0][bs1_1][bs1_2];"), "{f}");
    for (k, x) in [(0, 0), (1, 100), (2, 200)] {
        assert!(
            f.contains(&format!("[bs1_{k}]crop=w=50:h=50:x={x}:y=0,pixelize=width=10:height=10:enable='between(n,15,44)'[bb1_{k}]")),
            "{f}"
        );
    }
    assert!(f.contains("[bm1][bb1_0]overlay=x=0:y=0:"), "{f}");
    assert!(f.contains("[v2][bb1_1]overlay=x=100:y=0:"), "{f}");
    assert!(
        f.contains("[v3][bb1_2]overlay=x=200:y=0:eof_action=pass:enable='between(n,15,44)'[v4]"),
        "{f}"
    );
    // A clip between blurs ends the row: the blur above it crops the picture with the clip on it.
    assert!(f.contains("[v5]split[bm5][bs5];"), "{f}");
    assert!(f.contains("[v6]format=pix_fmts=yuv420p:color_spaces=bt709:color_ranges=tv,setparams=range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709[vout]"), "{f}");
}

#[test]
fn a_pixelate_layer_uses_blocks_scaled_to_the_output_size() {
    let mut o = opts();
    (o.width, o.height) = (960.0, 540.0);
    (o.project_width, o.project_height) = (Some(1920.0), Some(1080.0));
    let b = blur(1200.0, 40.0, 520.0, 60.0, BlurKind::Pixelate, 25.0);
    let g = build_graph(&[b], &o).unwrap();
    assert!(
        g.filter.contains(
            "[v0]split[bm0][bs0];[bs0]crop=w=260:h=30:x=600:y=20,pixelize=width=13:height=13:enable='between(n,15,44)'[bb0];[bm0][bb0]overlay=x=600:y=20"
        ),
        "{}",
        g.filter
    );
}

#[test]
fn a_blur_region_is_clipped_to_the_frame_and_one_wholly_outside_does_nothing() {
    let part = blur(-50.0, 1000.0, 300.0, 300.0, BlurKind::Blur, 10.0);
    let g = build_graph(&[part], &opts()).unwrap();
    assert!(
        g.filter.contains("crop=w=250:h=80:x=0:y=1000,"),
        "{}",
        g.filter
    );
    let out = blur(1920.0, 0.0, 100.0, 100.0, BlurKind::Blur, 10.0);
    let g = build_graph(&[out], &opts()).unwrap();
    assert!(!g.filter.contains("split"), "{}", g.filter);
    assert!(g.filter.contains("[v0]format=pix_fmts=yuv420p:color_spaces=bt709:color_ranges=tv,setparams=range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709[vout]"));
    let thin = blur(10.0, 10.0, 1.0, 500.0, BlurKind::Blur, 10.0);
    let g = build_graph(&[thin], &opts()).unwrap();
    assert!(
        g.filter.contains("crop=w=2:h=500:x=10:y=10,"),
        "{}",
        g.filter
    );
}

// --- adjustment clips (pro editor, stage 5) --------------------------------------------------------------------

fn adjustment(color: serde_json::Value) -> Layer {
    let mut l = layer(
        LayerKind::Adjustment,
        LayerSource::Beneath { beneath: true },
    );
    (l.start, l.end, l.z) = (15, 45, 1);
    l.key_from = Some(0);
    l.color = serde_json::from_value(color).unwrap();
    l
}

#[test]
fn an_adjustment_puts_the_picture_so_far_through_its_colour_and_back() {
    let base = layer(LayerKind::Video, vsrc("a.mp4", None));
    let a = adjustment(serde_json::json!({"exposure": 1.0}));
    let mut b = blur(0.0, 0.0, 50.0, 50.0, BlurKind::Blur, 10.0);
    b.z = 2;
    let g = build_graph(&[base, a, b], &opts()).unwrap();
    let f = &g.filter;
    // The picture so far goes on by itself and, changed, over itself in the clip's frames only.
    assert!(f.contains("[v1]split[v2][b1000001];"), "{f}");
    assert!(
        f.contains("[b1000001]scale=flags=bicubic+accurate_rnd+full_chroma_int,format=rgba,"),
        "{f}"
    );
    assert!(f.contains("[v2][l1000001]overlay@v1000001="), "{f}");
    assert!(f.contains("enable='between(n,15,44)'[v3]"), "{f}");
    assert!(!f.contains("drawbox"), "{f}");
    // What lies above it takes the adjusted picture.
    assert!(f.contains("[v3]split[bm3][bs3];"), "{f}");
    assert_eq!(g.inputs.len(), 1);
}

#[test]
fn an_adjustment_that_changes_nothing_or_is_in_a_sound_graph_adds_nothing() {
    let base = || layer(LayerKind::Video, vsrc("a.mp4", None));
    let alone = build_graph(&[base()], &opts()).unwrap().filter;
    let none = adjustment(serde_json::json!({"exposure": 0.0}));
    assert_eq!(build_graph(&[base(), none], &opts()).unwrap().filter, alone);
    let mut o = opts();
    o.only = Some(Only::Audio);
    let a = adjustment(serde_json::json!({"exposure": 1.0}));
    assert!(!build_graph(&[a], &o).unwrap().filter.contains("split"));
}

/// A chroma key goes into the clip's own picture, before its colour; drawn masks go in between the look and the
/// transform, as one picture when nothing moves and one a frame when something does.
#[test]
fn a_key_and_drawn_masks_have_their_place_in_the_chain() {
    let clip = || layer(LayerKind::Video, vsrc("a.mp4", None));
    let plain = build_graph(&[clip()], &opts()).unwrap();
    assert!(plain.masks.is_empty());
    let mut l = clip();
    l.chroma = Some(
        serde_json::from_value(
            serde_json::json!({"color": "#1ec832", "range": 0.5, "edge": 0.25, "spill": 0.5}),
        )
        .unwrap(),
    );
    l.color = serde_json::from_value(serde_json::json!({"exposure": 1.0})).unwrap();
    let g = build_graph(&[l.clone()], &opts()).unwrap();
    let f = &g.filter;
    let key = f
        .find("chromakey=color=0x005840:yuv=1:similarity=0.2:blend=0.1")
        .unwrap_or_else(|| panic!("{f}"));
    let spill = f
        .find("despill=type=green:mix=0.5:expand=0:red=0:green=-0.5:blue=0")
        .unwrap_or_else(|| panic!("{f}"));
    assert!(
        key < spill && spill < f.find("@c0").or(f.find("lut")).unwrap_or(usize::MAX),
        "{f}"
    );

    l.shapes = serde_json::from_value(
        serde_json::json!([{"id": "a", "kind": "rect", "x": 0, "y": 0, "w": 100, "h": 50}]),
    )
    .unwrap();
    let g = build_graph(&[l.clone()], &opts()).unwrap();
    assert_eq!(g.masks.len(), 1);
    assert_eq!(g.masks[0].frames.len(), 1);
    assert_eq!(g.inputs.len(), 2);
    assert_eq!(&g.inputs[1][..2], ["-loop", "1"]);
    l.shapes = serde_json::from_value(
        serde_json::json!([{"id": "a", "kind": "rect", "y": 0, "w": 100, "h": 50,
        "x": {"keys": [{"f": 0, "v": 0}, {"f": 10, "v": 10}]}}]),
    )
    .unwrap();
    let g = build_graph(&[l], &opts()).unwrap();
    assert!(g.masks[0].frames.len() > 1);
    assert!(
        g.inputs[1].iter().any(|a| a == "png_pipe"),
        "{:?}",
        g.inputs[1]
    );
}

#[test]
fn an_audio_only_graph_skips_blur_layers() {
    let b = blur(0.0, 0.0, 100.0, 100.0, BlurKind::Blur, 10.0);
    let mut o = opts();
    o.only = Some(Only::Audio);
    let g = build_graph(&[b], &o).unwrap();
    assert!(!g.filter.contains("gblur"));
}

// --- Keyframes and native looks (stage 1, Task 10): the full layer chain with constant values ------------------

use ovs_project::{Blend, Channels, Color, Key, PresetEffect, PresetKind, PresetSettings};
use ovs_render::compose::chain::{self, place};
use ovs_render::compose::color::{ColorUse, color_filters, levels_for, temperature_params};
use ovs_render::compose::values::{NEUTRAL, values_at};

fn color(exposure: f64) -> Color {
    Color {
        exposure: Some(Keyed::Num(exposure)),
        ..Default::default()
    }
}

fn flash(amount: f64) -> PresetEffect {
    PresetEffect {
        id: "fx1".into(),
        effect: PresetKind::Flash,
        on: true,
        settings: PresetSettings {
            at: 0,
            length: 10,
            strength: amount,
            speed: None,
            seed: None,
            color: Some("#ff8000".into()),
        },
        channels: Channels {
            wash: Some(vec![Key {
                f: 0,
                v: amount,
                ease: None,
                ..Default::default()
            }]),
            ..Default::default()
        },
    }
}

/// The filters of the chain that ends in `[l{idx}]`, by name (the text before `=`).
fn chain_names(filter: &str, idx: usize) -> Vec<String> {
    let part = filter
        .split(';')
        .find(|p| p.ends_with(&format!("[l{idx}]")))
        .unwrap_or_else(|| panic!("no [l{idx}] in {filter}"));
    let body = &part[part.find(']').unwrap() + 1..part.len() - format!("[l{idx}]").len()];
    body.split(',')
        .map(|f| f.split('=').next().unwrap().to_string())
        .collect()
}

#[test]
fn a_legacy_layer_builds_todays_text() {
    let l = layer(LayerKind::Video, vsrc("a.mp4", None));
    assert!(chain::is_legacy(&l));
    let g = build_graph(&[l], &opts()).unwrap();
    assert_eq!(
        g.filter,
        "color=c=black:s=1920x1080:r=30:d=3,format=yuv420p,setparams=range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709[v0];\
[0:v]fps=30:start_time=0,tpad=stop_mode=clone:stop=62,trim=end_pts=62,setpts=PTS-STARTPTS+0/(30*TB),scale=flags=bicubic+accurate_rnd+full_chroma_int,format=rgba,scale=w=1920:h=1080:force_original_aspect_ratio=decrease,setsar=1[l0];\
[v0][l0]overlay=x='(main_w-overlay_w)/2+0':y='(main_h-overlay_h)/2+0':eof_action=pass:enable='between(n,0,59)'[v1];\
[v1]format=pix_fmts=yuv420p:color_spaces=bt709:color_ranges=tv,setparams=range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709[vout];anullsrc=r=48000:cl=stereo:d=3[aout]"
    );
    // A keyed number, a new transform field, a colour block or an effect each leave the legacy path.
    let mut k = layer(LayerKind::Video, vsrc("a.mp4", None));
    k.transform.x = Keyed::Keys {
        keys: vec![
            Key {
                f: 0,
                v: 0.0,
                ease: None,
                ..Default::default()
            },
            Key {
                f: 9,
                v: 5.0,
                ease: None,
                ..Default::default()
            },
        ],
    };
    assert!(!chain::is_legacy(&k));
    let mut f = layer(LayerKind::Video, vsrc("a.mp4", None));
    f.transform.flip_y = Some(true);
    assert!(!chain::is_legacy(&f));
    let mut c = layer(LayerKind::Video, vsrc("a.mp4", None));
    c.color = Some(color(0.5));
    assert!(!chain::is_legacy(&c));
    let mut e = layer(LayerKind::Video, vsrc("a.mp4", None));
    e.effects = vec![flash(1.0)];
    assert!(!chain::is_legacy(&e));
    // So does a page effect (stage 3).
    let mut p = layer(LayerKind::Video, vsrc("a.mp4", None));
    p.pages = vec![
        serde_json::from_value(
            serde_json::json!({"id": "e1", "effect": "effects/glow.html", "on": true, "settings": {}}),
        )
        .unwrap(),
    ];
    assert!(!chain::is_legacy(&p));
}

#[test]
fn crop_flip_and_colour_go_before_the_fit() {
    let mut l = layer(LayerKind::Video, vsrc("a.mp4", None));
    l.key_from = Some(0);
    l.transform.flip_x = Some(true);
    l.transform.crop_left = Some(Keyed::Num(0.25));
    l.transform.crop_bottom = Some(Keyed::Num(0.1));
    l.transform.opacity = Keyed::Num(0.5);
    l.transform.rotation = Keyed::Num(30.0);
    l.color = Some(color(-1.0));
    l.effects = vec![flash(0.5)];
    let g = build_graph(&[l], &opts()).unwrap();
    let names = chain_names(&g.filter, 0);
    assert_eq!(
        names,
        [
            "fps",
            "tpad",
            "trim",
            "setpts",
            "scale",
            "format",
            "hflip",
            "drawbox",
            "drawbox",
            "colorlevels@c0",
            "drawbox@w0_0",
            "scale",
            "pad",
            "setsar",
            "colorchannelmixer@o0",
            "rotate@r0",
            "scale@s0",
        ],
        "{}",
        g.filter
    );
    let f = &g.filter;
    assert!(
        f.contains("drawbox=x=iw*0.25-iw:y=0:w=iw:h=ih:t=fill:color=black@0:replace=1"),
        "{f}"
    );
    assert!(
        f.contains("drawbox=x=0:y=ih-ih*0.1:w=iw:h=ih:t=fill:color=black@0:replace=1"),
        "{f}"
    );
    assert!(
        f.contains("drawbox@w0_0=x=0:y=0:w=iw:h=ih:t=fill:color=0xff8000@0.5"),
        "{f}"
    );
    assert!(
        f.contains("scale=w=1920:h=1080:force_original_aspect_ratio=decrease,pad=w=1920:h=1080:x=(ow-iw)/2:y=(oh-ih)/2:color=black@0,setsar=1"),
        "{f}"
    );
    // D = even ceil of hypot(1920, 1080) = 2203 → 2204.
    assert!(
        f.contains("rotate@r0=a=0.523599:c=none:ow=2204:oh=2204"),
        "{f}"
    );
    assert!(f.contains("[v0][l0]overlay@v0=x="), "{f}");
    assert!(
        f.contains(":eof_action=pass:enable='between(n,0,59)'[v1]"),
        "{f}"
    );
}

#[test]
fn the_fit_box_grows_with_the_largest_scale_of_the_chunk_up_to_three() {
    let mut l = layer(LayerKind::Video, vsrc("a.mp4", None));
    l.key_from = Some(0);
    l.transform.scale_x = Some(Keyed::Num(1.5));
    l.transform.scale = Keyed::Num(1.2);
    let f = build_graph(std::slice::from_ref(&l), &opts())
        .unwrap()
        .filter;
    // ss = 1.2 · 1.5 = 1.8 → a 3456×1944 box, drawn at 1920·1.2·1.5/1.8 × 1080·1.2/1.8.
    assert!(
        f.contains("scale=w=3456:h=1944:force_original_aspect_ratio=decrease"),
        "{f}"
    );
    assert!(f.contains("scale@s0=w=3456:h=1296"), "{f}");
    l.transform.scale = Keyed::Num(4.0);
    let f = build_graph(&[l], &opts()).unwrap().filter;
    assert!(
        f.contains("scale=w=5760:h=3240:force_original_aspect_ratio=decrease"),
        "{f}"
    );
}

#[test]
fn anchor_moves_the_pivot_not_the_picture() {
    let canvas = (1920.0, 1080.0);
    let mut v = NEUTRAL;
    v.x = 40.0;
    v.y = -20.0;
    let plain = place(&v, canvas, false, (1920.0, 1080.0), 0.5, 1.0);
    v.anchor_x = 300.0;
    v.anchor_y = -120.0;
    let anchored = place(&v, canvas, false, (1920.0, 1080.0), 0.5, 1.0);
    assert_eq!(plain, anchored);
    assert_eq!((plain.x, plain.y), (20.0 + 0.0, -10.0 + 0.0));
    // Scaled about the anchor: the anchor point stays where it was.
    let kx = 0.5;
    let anchor_on_screen = |p: &chain::Placement, s: f64| {
        (
            p.x + p.out_w / 2.0 + s * kx * v.anchor_x,
            p.y + p.out_h / 2.0 + s * kx * v.anchor_y,
        )
    };
    v.scale = 2.0;
    let big = place(&v, canvas, false, (3840.0, 2160.0), kx, 2.0);
    assert_eq!((big.out_w, big.out_h), (3840.0, 2160.0));
    let (a, b) = (
        anchor_on_screen(&anchored, 1.0),
        anchor_on_screen(&big, 2.0),
    );
    assert!(
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9,
        "{a:?} {b:?}"
    );
    // Rotated a quarter turn clockwise about the anchor: the anchor point stays too.
    v.scale = 1.0;
    v.rotation = 90.0;
    let d = (1920f64.hypot(1080.0)).ceil();
    let d = d + d % 2.0;
    let turned = place(&v, canvas, true, (1920.0, 1080.0), kx, 1.0);
    assert_eq!((turned.out_w, turned.out_h), (d, d));
    assert!((turned.angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    // The anchor (300, -120) turned clockwise by 90° is (120, 300) from the picture's centre.
    let at = (
        turned.x + turned.out_w / 2.0 + kx * 120.0,
        turned.y + turned.out_h / 2.0 + kx * 300.0,
    );
    assert!(
        (at.0 - a.0).abs() < 1e-9 && (at.1 - a.1).abs() < 1e-9,
        "{at:?} {a:?}"
    );
}

#[test]
fn levels_for_matches_the_affine_grade() {
    for e in [-1.0, 0.0, 1.5] {
        for c in [-0.5, 0.0, 0.8] {
            let l = levels_for(e, c);
            for v in [l.imin, l.imax, l.omin, l.omax] {
                assert!((-1.0..=1.0).contains(&v), "{e} {c} {l:?}");
            }
            assert!(
                l.imin >= 0.0,
                "a negative input black point asks colorlevels to measure it"
            );
            assert!(l.omin >= 0.0 && l.omax <= 1.0, "{l:?}");
            let a = (1.0 + c) * 2f64.powf(e);
            let b = 0.5 * (1.0 - (1.0 + c));
            for i in 0..=255 {
                let x = i as f64 / 255.0;
                // colorlevels: out = (in − imin)·(omax − omin)/(imax − imin) + omin, clipped.
                let got =
                    ((x - l.imin) * (l.omax - l.omin) / (l.imax - l.imin) + l.omin).clamp(0.0, 1.0);
                let want = (a * x + b).clamp(0.0, 1.0);
                assert!(
                    (got - want).abs() <= 1.0 / 255.0,
                    "e {e} c {c} in {i}: {got} vs {want}"
                );
            }
        }
    }
}

#[test]
fn warm_is_3500k_and_cool_is_12000k() {
    assert_eq!(temperature_params(0.4), (3500.0, 0.4));
    assert_eq!(temperature_params(-0.25), (12000.0, 0.25));
    assert_eq!(temperature_params(0.0).1, 0.0);
    let mut v = NEUTRAL;
    v.temperature = -0.5;
    v.saturation = 0.3;
    v.vibrance = -0.2;
    let used = ColorUse {
        levels: false,
        temperature: true,
        saturation: true,
        vibrance: true,
    };
    assert_eq!(
        color_filters(&v, 3, used),
        [
            "colortemperature@t3=temperature=12000:mix=0.5:pl=0",
            "huesaturation@h3=saturation=0.3:strength=100",
            "vibrance@b3=intensity=-0.2",
        ]
    );
    v.exposure = -1.0;
    let all = ColorUse {
        levels: true,
        ..used
    };
    let f = color_filters(&v, 3, all);
    assert!(f[0].starts_with("colorlevels@c3=rimin=0:gimin=0:bimin=0:rimax=1:gimax=1:bimax=1:romin=0:gomin=0:bomin=0:romax=0.5:gomax=0.5:bomax=0.5"), "{f:?}");
}

#[test]
fn blend_screen_uses_a_black_canvas_and_gbrp() {
    let mut base = layer(LayerKind::Video, vsrc("base.mp4", None));
    base.item_id = "base".into();
    let mut top = layer(LayerKind::Video, vsrc("top.mp4", None));
    top.z = 1;
    top.start = 30;
    top.transform.blend = Some(Blend::Screen);
    let g = build_graph(&[base, top], &opts()).unwrap();
    let f = &g.filter;
    assert!(f.contains("color=c=black:s=1920x1080:r=30:d=3[k1]"), "{f}");
    assert!(f.contains("[k1][l1]overlay@v1=x="), "{f}");
    // The layer goes onto its canvas in planar RGB: its edges are not chroma-subsampled before the blend.
    assert!(
        f.contains(":eof_action=pass:format=gbrp:enable='between(n,30,59)',format=gbrp[kb1]"),
        "{f}"
    );
    assert!(
        f.contains("[v1]scale=flags=bicubic+accurate_rnd+full_chroma_int,format=gbrp[vb1]"),
        "{f}"
    );
    assert!(f.contains(",format=gbrp[kb1]"), "{f}");
    assert!(
        f.contains("[vb1][kb1]blend=all_mode=screen:enable='between(n,30,59)',format=pix_fmts=yuv420p:color_spaces=bt709:color_ranges=tv[v2]"),
        "{f}"
    );
    let mut m = layer(LayerKind::Video, vsrc("top.mp4", None));
    m.transform.blend = Some(Blend::Multiply);
    let f = build_graph(&[m], &opts()).unwrap().filter;
    assert!(f.contains("color=c=white:s=1920x1080"), "{f}");
    assert!(f.contains("blend=all_mode=multiply"), "{f}");
    let mut a = layer(LayerKind::Video, vsrc("top.mp4", None));
    a.transform.blend = Some(Blend::Add);
    let f = build_graph(&[a], &opts()).unwrap().filter;
    assert!(
        f.contains("color=c=black:s=1920x1080") && f.contains("blend=all_mode=addition"),
        "{f}"
    );
}

#[test]
fn a_scene_layer_takes_the_chain_without_colour_or_washes() {
    let mut sc = layer(
        LayerKind::Video,
        LayerSource::Scene {
            scene: "a.tsx".into(),
            props: Default::default(),
            in_sec: 0.0,
            duration_frames: None,
        },
    );
    sc.item_id = "s1".into();
    sc.key_from = Some(0);
    sc.transform.flip_y = Some(true);
    // Even when a layer of a scene carries a colour block and a flash (resolve gives scenes neither), the chain
    // leaves them out.
    sc.color = Some(color(-1.0));
    sc.effects = vec![flash(0.5)];
    assert_eq!(values_at(&sc, 0.0).washes.len(), 1);
    assert_ne!(values_at(&sc, 0.0).exposure, 0.0);
    let mut o = opts();
    o.scene_files.insert("s1".into(), "out.mov".into());
    let f = build_graph(&[sc], &o).unwrap().filter;
    let names = chain_names(&f, 0);
    assert_eq!(
        names,
        [
            "setpts", "scale", "format", "vflip", "scale", "pad", "setsar", "scale@s0"
        ],
        "{f}"
    );
    assert!(
        !f.contains("colorlevels") && !f.contains("drawbox@w"),
        "{f}"
    );
}

#[test]
fn neutral_values_and_a_keyed_volume_keep_the_legacy_text() {
    let plain = build_graph(&[layer(LayerKind::Video, vsrc("a.mp4", None))], &opts())
        .unwrap()
        .filter;
    let mut l = layer(LayerKind::Video, vsrc("a.mp4", None));
    let t = &mut l.transform;
    t.flip_x = Some(false);
    t.flip_y = Some(false);
    t.blend = Some(Blend::Normal);
    for c in [
        &mut t.crop_left,
        &mut t.crop_right,
        &mut t.crop_top,
        &mut t.crop_bottom,
        &mut t.anchor_x,
        &mut t.anchor_y,
    ] {
        *c = Some(Keyed::Num(0.0));
    }
    t.scale_x = Some(Keyed::Num(1.0));
    t.scale_y = Some(Keyed::Num(1.0));
    let mut c = color(0.0);
    c.vibrance = Some(Keyed::Num(0.0));
    l.color = Some(c);
    let mut off = flash(1.0);
    off.on = false;
    l.effects = vec![off];
    l.volume_db = Keyed::Keys {
        keys: vec![
            Key {
                f: 0,
                v: -6.0,
                ease: None,
                ..Default::default()
            },
            Key {
                f: 30,
                v: 0.0,
                ease: None,
                ..Default::default()
            },
        ],
    };
    l.key_from = Some(0);
    assert!(chain::is_legacy(&l));
    assert_eq!(build_graph(&[l.clone()], &opts()).unwrap().filter, plain);
    // A keyed field, even one whose keys hold a neutral value, leaves the legacy path.
    l.transform.crop_left = Some(Keyed::Keys {
        keys: vec![Key {
            f: 0,
            v: 0.0,
            ease: None,
            ..Default::default()
        }],
    });
    assert!(!chain::is_legacy(&l));
}

// --- Keyframes and native looks (stage 1, Task 11): keyed values through sendcmd --------------------------------

use ovs_project::Ease;
use ovs_render::compose::values::FrameValues;

fn key(f: i64, v: f64, ease: Option<Ease>) -> Key {
    Key {
        f,
        v,
        ease,
        ..Default::default()
    }
}

fn keys(k: Vec<Key>) -> Keyed {
    Keyed::Keys { keys: k }
}

/// Splits on `sep` where it is not escaped with a backslash (sendcmd text inside a filter is escaped).
fn split_unescaped(s: &str, sep: char) -> Vec<String> {
    let (mut out, mut cur, mut it) = (vec![], String::new(), s.chars());
    while let Some(c) = it.next() {
        if c == '\\' {
            cur.push(c);
            if let Some(n) = it.next() {
                cur.push(n);
            }
        } else if c == sep {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out
}

/// Takes one level of backslash escaping away.
fn unescape(s: &str) -> String {
    let (mut out, mut it) = (String::new(), s.chars());
    while let Some(c) = it.next() {
        if c == '\\' {
            if let Some(n) = it.next() {
                out.push(n);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// The filters of the chain that ends in `[l{idx}]`, whole (escaped commas inside an option stay in their filter).
fn chain_filters(filter: &str, idx: usize) -> Vec<String> {
    let end = format!("[l{idx}]");
    let part = split_unescaped(filter, ';')
        .into_iter()
        .find(|p| p.ends_with(&end))
        .unwrap_or_else(|| panic!("no {end} in {filter}"));
    let body = part[part.find(']').unwrap() + 1..part.len() - end.len()].to_string();
    split_unescaped(&body, ',')
}

/// The sendcmd text of the layer whose chain ends in `[l{idx}]`, unescaped, if it has one: its chain's commands and its
/// overlay's (which ride on the overlay's generated input: `[vc{idx}]`, `[c{idx}]` or `[k{idx}]`, see
/// [`overlay_sendcmd_of`]), merged into one text by time, the overlay's last in each interval.
fn sendcmd_of(filter: &str, idx: usize) -> Option<String> {
    let own = chain_filters(filter, idx)
        .into_iter()
        .find_map(|f| f.strip_prefix("sendcmd=c=").map(|c| unescape(&unescape(c))));
    let parse = |t: &str| -> Vec<(String, String)> {
        t.split(';')
            .map(|i| {
                let (at, rest) = i.split_once(' ').unwrap();
                (at.to_string(), rest.to_string())
            })
            .collect()
    };
    let mut merged = own.as_deref().map(parse).unwrap_or_default();
    for (at, rest) in overlay_sendcmd_of(filter, idx)
        .as_deref()
        .map(parse)
        .unwrap_or_default()
    {
        match merged.iter_mut().find(|(t, _)| *t == at) {
            Some((_, r)) => *r = format!("{r}, {rest}"),
            None => merged.push((at, rest)),
        }
    }
    merged.sort_by(|a, b| {
        a.0.parse::<f64>()
            .unwrap()
            .total_cmp(&b.0.parse::<f64>().unwrap())
    });
    (!merged.is_empty()).then(|| {
        merged
            .into_iter()
            .map(|(t, r)| format!("{t} {r}"))
            .collect::<Vec<_>>()
            .join(";")
    })
}

/// The sendcmd text on the generated input of layer `idx`'s overlay (the black base, its canvas or its blend canvas),
/// unescaped, if it has one.
fn overlay_sendcmd_of(filter: &str, idx: usize) -> Option<String> {
    let labels = [
        format!("[vc{idx}]"),
        format!("[c{idx}]"),
        format!("[k{idx}]"),
    ];
    let part = split_unescaped(filter, ';').into_iter().find_map(|p| {
        let l = labels.iter().find(|l| p.ends_with(l.as_str()))?;
        Some(p[..p.len() - l.len()].to_string())
    })?;
    // Without its input label (`[v0]`), if it has one.
    let body = match part.strip_prefix('[') {
        Some(r) => r.split_once(']').unwrap().1.to_string(),
        None => part,
    };
    split_unescaped(&body, ',')
        .into_iter()
        .find_map(|f| f.strip_prefix("sendcmd=c=").map(|c| unescape(&unescape(c))))
}

/// One sendcmd command: (target, option, value).
type Command = (String, String, String);

/// (time, commands) per interval of sendcmd text.
fn intervals(text: &str) -> Vec<(String, Vec<Command>)> {
    text.split(';')
        .map(|i| {
            let (t, rest) = i.split_once(' ').unwrap();
            let cmds = rest
                .split(',')
                .map(|c| {
                    let w: Vec<&str> = c.split_whitespace().collect();
                    assert_eq!(w.len(), 4, "{c}");
                    assert_eq!(w[0], "[enter]", "{c}");
                    (w[1].to_string(), w[2].to_string(), w[3].to_string())
                })
                .collect();
            (t.to_string(), cmds)
        })
        .collect()
}

fn per_frame(l: &Layer, range: Range) -> Vec<(i64, FrameValues)> {
    (l.start.max(range.start)..l.end.min(range.end))
        .map(|f| (f - range.start, values_at(l, f as f64)))
        .collect()
}

fn keyed_x(k: Vec<Key>) -> Layer {
    let mut l = layer(LayerKind::Video, vsrc("a.mp4", None));
    l.end = 90;
    l.key_from = Some(0);
    l.transform.x = keys(k);
    l
}

#[test]
fn a_chunk_where_keys_hold_is_static() {
    // Keys at 0 and 10; the chunk 30..90 sees only the value held after the last key.
    let l = keyed_x(vec![key(0, -50.0, None), key(10, 100.0, None)]);
    let mut o = opts();
    o.range = Range { start: 30, end: 90 };
    let f = build_graph(std::slice::from_ref(&l), &o).unwrap().filter;
    assert!(!f.contains("sendcmd") && !f.contains("eval=frame"), "{f}");
    // The same text as a layer whose x is the constant 100 on the full chain.
    let held = keyed_x(vec![key(0, 100.0, None)]);
    assert!(!chain::is_legacy(&held));
    assert_eq!(f, build_graph(&[held], &o).unwrap().filter);
    // Before the first key the value holds too: keys at 60 and 80, chunk 0..30.
    let late = keyed_x(vec![key(60, 0.0, None), key(80, 100.0, None)]);
    o.range = Range { start: 0, end: 30 };
    let f = build_graph(&[late], &o).unwrap().filter;
    assert!(!f.contains("sendcmd"), "{f}");
    // A chunk the keys move in gets commands.
    o.range = Range { start: 0, end: 90 };
    let f = build_graph(&[l], &o).unwrap().filter;
    assert!(f.contains("sendcmd=c="), "{f}");
}

#[test]
fn held_stretches_emit_no_commands() {
    let l = keyed_x(vec![
        key(0, 0.0, Some(Ease::Hold)),
        key(10, 40.0, Some(Ease::Hold)),
        key(50, 80.0, None),
    ]);
    let range = Range { start: 0, end: 90 };
    let pf = per_frame(&l, range);
    let text = chain::commands(
        &pf,
        0,
        30.0,
        (1920.0, 1080.0),
        false,
        (1920.0, 1080.0),
        1.0,
        1.0,
        ColorUse::default(),
    );
    // One interval at frame 10 and one at frame 50 (half a frame early), each moving the overlay only.
    assert_eq!(
        text,
        "0.316667 [enter] overlay@v0 x 40;1.65 [enter] overlay@v0 x 80"
    );
    let f = build_graph(&[l], &opts()).unwrap().filter;
    assert_eq!(sendcmd_of(&f, 0).as_deref(), Some(text.as_str()), "{f}");
    // Nothing else is animated: the scale stays static, the overlay evaluates per frame.
    assert!(!f.contains("scale@s0=w=1920:h=1080:eval=frame"), "{f}");
    assert!(f.contains("overlay@v0=x=0:y=0:eval=frame:"), "{f}");
}

#[test]
fn a_moving_layer_is_drawn_on_its_own_canvas() {
    // Over another clip, the overlay that takes the commands waits on a generated canvas, never on the picture so
    // far (which may lag behind the layer's branch); the canvas then goes on the picture statically.
    let mut under = layer(LayerKind::Video, vsrc("under.mp4", None));
    under.end = 90;
    let mut l = keyed_x(vec![key(0, 0.0, None), key(30, 10.5, None)]);
    l.z = 1;
    let f = build_graph(&[under.clone(), l.clone()], &opts())
        .unwrap()
        .filter;
    let parts = split_unescaped(&f, ';');
    // The overlay's commands ride on the canvas (a generator, made a frame at a time as the overlay asks), not in
    // the layer's chain, whose frames can queue at the overlay.
    let canvas = parts.iter().find(|p| p.ends_with("[c1]")).unwrap();
    assert!(
        canvas.starts_with("color=c=black@0:s=1920x1080:r=30:d=3,format=rgba,sendcmd=c="),
        "{canvas}"
    );
    assert!(
        !chain_filters(&f, 1)
            .iter()
            .any(|c| c.starts_with("sendcmd")),
        "{f}"
    );
    for p in [
        "[c1][l1]overlay@v1=x=0:y=0:eval=frame:format=rgb:eof_action=pass:enable='between(n,0,89)'[p1]",
        "[v1][p1]overlay=x=0:y=0:eof_action=pass:enable='between(n,0,89)'[v2]",
    ] {
        assert!(parts.contains(&p.to_string()), "{p}: {f}");
    }
    // In RGB, whole pixels: x = 0.35·n sends a command only when the pixel changes: ten in 30 frames, 1 to 10.
    let xs = |f: &str, idx: usize| -> Vec<i64> {
        intervals(&sendcmd_of(f, idx).unwrap())
            .iter()
            .map(|(_, c)| c[0].2.parse().unwrap())
            .collect()
    };
    assert_eq!(xs(&f, 1), (1..=10).collect::<Vec<i64>>(), "{f}");
    // Alone on the black base (a generator: it never lags), the layer goes straight on, on even pixels as a
    // yuv420p overlay draws them: five commands.
    l.z = 0;
    let f = build_graph(&[l], &opts()).unwrap().filter;
    assert!(!f.contains("[c0]"), "{f}");
    assert!(f.contains("[v0]sendcmd=c="), "{f}");
    assert!(
        f.contains(
            "[vc0][l0]overlay@v0=x=0:y=0:eval=frame:eof_action=pass:enable='between(n,0,89)'[v1]"
        ),
        "{f}"
    );
    assert_eq!(xs(&f, 0), [2, 4, 6, 8, 10], "{f}");
    // A layer that does not move keeps the plain overlay on the picture.
    let mut still = keyed_x(vec![key(0, 40.0, None)]);
    still.z = 1;
    let f = build_graph(&[under, still], &opts()).unwrap().filter;
    assert!(
        !f.contains("[c1]") && f.contains("[v1][l1]overlay@v1=x=40:y=0:eof_action=pass"),
        "{f}"
    );
    // Negative positions draw where ffmpeg puts them: −3.4 → −3 in RGB, −4 on yuv420p.
    assert_eq!(chain::drawn(-3.4, false), "-3");
    assert_eq!(chain::drawn(-3.4, true), "-4");
    assert_eq!(chain::drawn(5.9999999, true), "6");
}

#[test]
fn a_masked_layer_takes_its_commands_after_alphamerge() {
    let mut l = masked(0.0, 0.0, false, 0.0, 0.0);
    l.key_from = Some(0);
    l.transform.x = keys(vec![key(0, 0.0, None), key(30, 60.0, None)]);
    l.transform.opacity = keys(vec![key(0, 1.0, None), key(30, 0.5, None)]);
    let f = build_graph(&[l], &opts()).unwrap().filter;
    let parts = split_unescaped(&f, ';');
    let source = parts.iter().find(|p| p.ends_with("[s0]")).unwrap();
    assert!(!source.contains("sendcmd"), "{source}");
    let own = parts.iter().find(|p| p.ends_with("[l0]")).unwrap();
    assert!(own.starts_with("[am0]sendcmd=c="), "{own}");
    // The chain's own targets there; the overlay's on its generated input.
    assert!(!own.contains("overlay@v0"), "{own}");
    assert!(
        overlay_sendcmd_of(&f, 0).is_some_and(|t| t.contains("overlay@v0 x")),
        "{f}"
    );
}

#[test]
fn keyed_order_is_opacity_rotate_scale_overlay() {
    let mut l = keyed_x(vec![key(0, 0.0, None), key(30, 60.0, None)]);
    l.transform.opacity = keys(vec![key(0, 1.0, None), key(30, 0.5, None)]);
    l.transform.rotation = keys(vec![key(0, 0.0, None), key(30, 45.0, None)]);
    l.transform.scale = keys(vec![key(0, 1.0, None), key(30, 1.5, None)]);
    let f = build_graph(&[l], &opts()).unwrap().filter;
    let filters = chain_filters(&f, 0);
    let names: Vec<&str> = filters
        .iter()
        .map(|f| f.split('=').next().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "fps",
            "tpad",
            "trim",
            "setpts",
            "scale",
            "sendcmd",
            "format",
            "scale",
            "pad",
            "setsar",
            "colorchannelmixer@o0",
            "rotate@r0",
            "scale@s0",
        ],
        "{f}"
    );
    // The animated scale evaluates per frame and is the last filter before the overlay.
    assert!(filters.last().unwrap().ends_with(":eval=frame"), "{f}");
    assert!(f.contains("[vc0][l0]overlay@v0=x="), "{f}");
    let text = sendcmd_of(&f, 0).unwrap();
    let targets: std::collections::HashSet<(String, String)> = intervals(&text)
        .into_iter()
        .flat_map(|(_, c)| c.into_iter().map(|(t, o, _)| (t, o)))
        .collect();
    for (t, o) in [
        ("colorchannelmixer@o0", "aa"),
        ("rotate@r0", "a"),
        ("scale@s0", "w"),
        ("scale@s0", "h"),
        ("overlay@v0", "x"),
        ("overlay@v0", "y"),
    ] {
        assert!(targets.contains(&(t.into(), o.into())), "{t} {o}: {text}");
    }
    // Every frame from 1 to 30 changes, and only after the first.
    let iv = intervals(&text);
    assert_eq!(iv.len(), 30, "{text}");
    assert_eq!(iv[0].0, "0.016667");
}

#[test]
fn commands_target_unique_names_per_layer() {
    let mut a = keyed_x(vec![key(0, 0.0, None), key(30, 60.0, None)]);
    a.item_id = "a".into();
    a.transform.crop_left = Some(keys(vec![key(0, 0.0, None), key(20, 0.3, None)]));
    a.color = Some(Color {
        exposure: Some(keys(vec![key(0, 0.0, None), key(20, -1.0, None)])),
        contrast: None,
        saturation: Some(keys(vec![key(0, 0.0, None), key(20, 0.5, None)])),
        temperature: Some(keys(vec![key(0, 0.0, None), key(20, 0.5, None)])),
        vibrance: Some(keys(vec![key(0, 0.0, None), key(20, 0.5, None)])),
        ..Default::default()
    });
    let mut fl = flash(1.0);
    fl.channels.wash = Some(vec![key(0, 0.0, None), key(10, 1.0, None)]);
    a.effects = vec![fl];
    let mut b = keyed_x(vec![key(0, 0.0, None), key(30, -60.0, None)]);
    b.item_id = "b".into();
    b.z = 1;
    b.transform.opacity = keys(vec![key(0, 1.0, None), key(30, 0.0, None)]);
    let f = build_graph(&[a, b], &opts()).unwrap().filter;
    // Every named filter is defined once in the graph.
    let mut defined: Vec<String> = vec![];
    for part in split_unescaped(&f, ';') {
        for filter in split_unescaped(&part, ',') {
            // Past the input labels, up to the options.
            let mut s = filter.as_str();
            while s.starts_with('[') {
                s = &s[s.find(']').unwrap() + 1..];
            }
            let name = s.split('=').next().unwrap();
            if name.contains('@') {
                defined.push(name.to_string());
            }
        }
    }
    let unique: std::collections::HashSet<&String> = defined.iter().collect();
    assert_eq!(unique.len(), defined.len(), "{defined:?}");
    // Each layer's commands reach only its own filters.
    let targets = |idx: usize| -> std::collections::HashSet<String> {
        intervals(&sendcmd_of(&f, idx).unwrap())
            .into_iter()
            .flat_map(|(_, c)| c.into_iter().map(|(t, _, _)| t))
            .collect()
    };
    let (ta, tb) = (targets(0), targets(1));
    for (idx, ts) in [(0, &ta), (1, &tb)] {
        for t in ts {
            assert!(defined.contains(t), "{t} is not a filter of the graph: {f}");
            let id = t.split('@').nth(1).unwrap();
            assert_eq!(
                id[1..].split('_').next().unwrap(),
                idx.to_string(),
                "{t} in layer {idx}"
            );
        }
    }
    assert!(ta.is_disjoint(&tb));
    for t in [
        "drawbox@k0_l",
        "colorlevels@c0",
        "colortemperature@t0",
        "huesaturation@h0",
        "vibrance@b0",
        "drawbox@w0_0",
        "overlay@v0",
    ] {
        assert!(ta.contains(t), "{t}: {ta:?}");
    }
    for t in ["colorchannelmixer@o1", "overlay@v1"] {
        assert!(tb.contains(t), "{t}: {tb:?}");
    }
}

// --- Keyframes and native looks (stage 1, Task 12): keyed volume through asendcmd --------------------------------

/// The filters of the audio chain from `[{idx}:a]` to `[a{idx}]`, whole.
fn audio_filters(filter: &str, idx: usize) -> Vec<String> {
    let (from, end) = (format!("[{idx}:a]"), format!("[a{idx}]"));
    let part = split_unescaped(filter, ';')
        .into_iter()
        .find(|p| p.starts_with(&from) && p.ends_with(&end))
        .unwrap_or_else(|| panic!("no {from}…{end} in {filter}"));
    split_unescaped(&part[from.len()..part.len() - end.len()], ',')
}

/// An audio layer of 3 s (90 frames) whose volume goes from `a` to `b` dB over its first `frames` frames.
fn volume_fade(a: f64, b: f64, frames: i64) -> Layer {
    let mut l = layer(LayerKind::Audio, vsrc("tone.wav", None));
    l.end = 90;
    l.key_from = Some(0);
    l.volume_db = keys(vec![key(0, a, None), key(frames, b, None)]);
    l
}

#[test]
fn volume_keys_ramp_in_10_ms_steps() {
    // A 1 s fade −30 → 0 dB at 48 kHz: blocks of 480 samples, one command per block while the gain changes.
    let l = volume_fade(-30.0, 0.0, 30);
    let mut o = opts();
    o.sample_rate = Some(48000.0);
    let f = build_graph(std::slice::from_ref(&l), &o).unwrap().filter;
    let chain = audio_filters(&f, 0);
    // In a straight line after the layer's own timestamps start at 0, before its delay into the mix: nothing that
    // waits on another input lies between the commands and the gain they reach.
    let at = chain
        .iter()
        .position(|c| c == "asetnsamples=n=480:p=0")
        .unwrap_or_else(|| panic!("{chain:?}"));
    assert_eq!(chain[at - 1], "asetpts=PTS-STARTPTS");
    assert!(chain[at + 1].starts_with("asendcmd=c="), "{chain:?}");
    assert_eq!(chain[at + 2], "volume@g0=volume=0.031623:eval=frame");
    assert_eq!(chain.len(), at + 3, "{chain:?}");
    let text = unescape(&unescape(
        chain[at + 1].strip_prefix("asendcmd=c=").unwrap(),
    ));
    let iv = intervals(&text);
    assert!((99..=100).contains(&iv.len()), "{} commands", iv.len());
    let mut prev = 10f64.powf(-30.0 / 20.0);
    for (i, (t, cmds)) in iv.iter().enumerate() {
        let block = i + 1;
        assert_eq!(cmds.len(), 1, "{t}");
        let (target, option, value) = &cmds[0];
        assert_eq!((target.as_str(), option.as_str()), ("volume@g0", "volume"));
        // Half a block before the block's first sample, so a time rounded to six places never misses it.
        let t: f64 = t.parse().unwrap();
        assert!(
            (t - (block as f64 - 0.5) / 100.0).abs() < 1e-6,
            "block {block} at {t}"
        );
        // The gain at the block's frame position, worked out by Rust (no ease in ffmpeg).
        let g: f64 = value.parse().unwrap();
        let frame = (block * 480) as f64 / 48000.0 * 30.0;
        let want = 10f64.powf(values_at(&l, frame).volume_db / 20.0);
        assert!((g - want).abs() < 1e-6, "block {block}: {g} want {want}");
        assert!(g > prev, "block {block}: {g} after {prev}");
        prev = g;
    }
    assert_eq!(prev, 1.0);
    // Blocks are a hundredth of a second at any rate.
    o.sample_rate = Some(44100.0);
    let f = build_graph(std::slice::from_ref(&l), &o).unwrap().filter;
    assert!(f.contains("asetnsamples=n=441:p=0"), "{f}");
}

#[test]
fn a_volume_held_over_the_chunk_keeps_todays_text() {
    let mut o = opts();
    o.range = Range { start: 45, end: 90 };
    // After the fade ends the gain holds at 0 dB: the chain of a plain 0 dB layer.
    let after = build_graph(&[volume_fade(-30.0, 0.0, 30)], &o)
        .unwrap()
        .filter;
    let mut plain = layer(LayerKind::Audio, vsrc("tone.wav", None));
    plain.end = 90;
    assert_eq!(after, build_graph(&[plain.clone()], &o).unwrap().filter);
    // Keys that hold −6 dB give today's `volume=-6dB`.
    let held = build_graph(&[volume_fade(-6.0, -6.0, 30)], &o)
        .unwrap()
        .filter;
    plain.volume_db = Keyed::Num(-6.0);
    assert_eq!(held, build_graph(&[plain], &o).unwrap().filter);
    assert!(
        !held.contains("asendcmd") && held.contains("volume=-6dB"),
        "{held}"
    );
}

#[test]
fn a_clips_keyed_volume_reaches_its_sound_while_its_picture_stays_legacy() {
    // A clip's two layers: the picture (keyed volume alone keeps it on the legacy path) and its sound.
    let mut v = volume_fade(-30.0, 0.0, 30);
    v.kind = LayerKind::Video;
    let mut a = volume_fade(-30.0, 0.0, 30);
    a.z = 1;
    assert!(chain::is_legacy(&v));
    let f = build_graph(&[v, a], &opts()).unwrap().filter;
    assert_eq!(sendcmd_of(&f, 0), None, "{f}");
    let chain = audio_filters(&f, 1);
    assert!(
        chain.iter().any(|c| c.starts_with("asendcmd=c=")),
        "{chain:?}"
    );
    assert!(
        chain.iter().any(|c| c.starts_with("volume@g1=")),
        "{chain:?}"
    );
}

// --- Clip speed (stage 2, Task 9): the time map in the video graph -----------------------------------------------

/// A video layer with speed over timeline frames `start..end`, its map starting at source frame `from`, its `in_sec`
/// the frame it shows first (as resolve sets it).
fn sped(speed: Keyed, from: i64, start: i64, end: i64) -> Layer {
    let mut l = layer(LayerKind::Video, vsrc("src.mp4", None));
    (l.start, l.end) = (start, end);
    l.item_id = "sp".into();
    l.speed = Some(ovs_project::SpeedMap {
        speed,
        from,
        cut: 0,
    });
    let first = l.time_map().unwrap().shown_frame(0.0);
    if let LayerSource::File { in_sec, .. } = &mut l.source {
        *in_sec = first as f64 / 30.0;
    }
    l
}

fn reversed(file: &str, end: i64) -> ovs_render::compose::graph::Reversed {
    ovs_render::compose::graph::Reversed {
        file: file.into(),
        end,
    }
}

fn arg_after<'a>(args: &'a [String], flag: &str) -> &'a str {
    &args[args.iter().position(|a| a == flag).unwrap() + 1]
}

#[test]
fn frame_pts_puts_each_file_frame_on_the_first_output_frame_showing_it() {
    use ovs_render::speed_media::frame_pts;
    // Half speed: every frame twice.
    assert_eq!(frame_pts(&[4, 4, 5, 5, 6, 6], 4), vec![0, 2, 4, 6]);
    // Three times: the frames never shown share the next shown one's output frame (fps keeps the later).
    assert_eq!(frame_pts(&[3, 6, 9], 3), vec![0, 1, 1, 1, 2, 2, 2, 3]);
    // The frame past the last shown one lands after the window.
    assert_eq!(frame_pts(&[7], 7), vec![0, 1]);
    assert_eq!(frame_pts(&[], 0), Vec::<i64>::new());
}

#[test]
fn a_speed_layer_reads_its_span_and_puts_every_file_frame_on_its_output_frame() {
    // Half speed from source frame 10, six frames from timeline frame 30: 10, 10, 11, 11, 12, 12.
    let g = build_graph(&[sped(Keyed::Num(0.5), 10, 30, 36)], &opts()).unwrap();
    // Frames 10..=12 and two more, on the grid from the file's start (from 8 frames early, the lead dropped).
    assert_eq!(
        g.inputs[0],
        ["-ss", "0.066667", "-t", "0.433333", "-i", "src.mp4"]
    );
    let cmds = escape_filter_text(
        "0.016667 [enter] setpts@p0 expr 2/(30*TB);0.05 [enter] setpts@p0 expr 4/(30*TB);0.083333 [enter] setpts@p0 expr 6/(30*TB)",
    );
    let want = format!(
        "[0:v]setpts=PTS+round(0.066667/TB),settb=1/30000,fps=30:start_time=0.066667,tpad=stop_mode=clone:stop=13,trim=start_pts=10:end_pts=15,setpts=PTS-STARTPTS,sendcmd=c={cmds},setpts@p0=expr=0/(30*TB),fps=30,setpts=PTS-STARTPTS+30/(30*TB),"
    );
    assert!(g.filter.contains(&want), "{}\nwant {want}", g.filter);
    // Fast: one command per output frame, not per file frame (3x from 0 over 4 frames reads 0..=9).
    let g = build_graph(&[sped(Keyed::Num(3.0), 0, 0, 4)], &opts()).unwrap();
    assert_eq!(arg_after(&g.inputs[0], "-t"), "0.4");
    assert_eq!(g.filter.matches(" expr ").count(), 4, "{}", g.filter);
}

#[test]
fn a_reversed_layer_reads_its_reversed_intermediate() {
    // Backwards at 1x from the range end 40: timeline frames 0..4 show 39, 38, 37, 36.
    let l = sped(Keyed::Num(-1.0), 40, 0, 4);
    let mut o = opts();
    assert!(
        build_graph(std::slice::from_ref(&l), &o).is_err(),
        "a reversed clip without its intermediate is refused"
    );
    o.speed_files.insert(
        "sp".into(),
        ovs_render::compose::graph::SpeedFiles {
            clip: Some(reversed("거꾸로 rev.mkv", 50)),
            ..Default::default()
        },
    );
    let g = build_graph(&[l], &o).unwrap();
    // File frame j of the intermediate is source frame 49 - j: 39 is j 10 (read from 8 frames early).
    assert_eq!(
        g.inputs[0],
        ["-ss", "0.066667", "-t", "0.466667", "-i", "거꾸로 rev.mkv"]
    );
    assert!(
        g.filter.contains("setpts@p0=expr=0/(30*TB)"),
        "{}",
        g.filter
    );
}

#[test]
fn a_smooth_layer_reads_its_file_straight_and_its_mask_as_before() {
    // Backwards at half speed from 20; the smooth file begins two frames before the clip.
    let mut l = sped(Keyed::Num(-0.5), 20, 0, 6);
    l.mask = Some(ovs_render::compose::resolve::LayerMask {
        file: "mask.mkv".into(),
        asset_id: "k1".into(),
        from_sec: 0.0,
        to_sec: 10.0,
        invert: false,
        feather: 0.0,
        grow: 0.0,
    });
    let mut o = opts();
    let smooth = Some(ovs_render::smooth::Smoothed {
        file: "부드럽게.mkv".into(),
        from: -2,
    });
    let mask = Some(reversed("rev mask.mkv", 20));
    o.speed_files.insert(
        "sp".into(),
        ovs_render::compose::graph::SpeedFiles {
            clip: None,
            mask,
            smooth,
        },
    );
    let g = build_graph(&[l], &o).unwrap();
    let straight = ovs_media::grid_read(2, 8, 30.0);
    assert_eq!(
        g.inputs[0],
        ["-ss", &straight.ss, "-t", &straight.t, "-i", "부드럽게.mkv"]
    );
    assert_eq!(arg_after(&g.inputs[1], "-i"), "rev mask.mkv");
    assert!(!g.filter.contains("setpts@p0"), "{}", g.filter);
    assert!(g.filter.contains("setpts@q0"), "{}", g.filter);
}

#[test]
fn one_frame_of_a_reversed_clip_needs_no_intermediate() {
    // Half speed backwards from 40: timeline frame 7 shows key time 40 - 3.5 - 1 = 35.5, frame 36.
    let l = sped(Keyed::Num(-0.5), 40, 0, 60);
    let mut o = opts();
    o.range = Range { start: 7, end: 8 };
    let g = build_graph(&[l], &o).unwrap();
    assert_eq!(g.inputs.len(), 1);
    assert_eq!(arg_after(&g.inputs[0], "-i"), "src.mp4");
    assert_eq!(arg_after(&g.inputs[0], "-ss"), "0.933333");
    assert!(
        !g.filter.contains("setpts@") && !g.filter.contains("sendcmd"),
        "{}",
        g.filter
    );
    assert!(
        g.filter
            .contains("[0:v]setpts=PTS+round(0.933333/TB),settb=1/30000,fps=30:start_time=0.933333,tpad=stop_mode=clone:stop=11,trim=start_pts=36:end_pts=39,setpts=PTS-STARTPTS+0/(30*TB)"),
        "{}",
        g.filter
    );
}

#[test]
fn a_masked_speed_layer_reads_its_mask_through_the_same_map() {
    // 2x from 0 over six frames: 0, 2, 4, 6, 8, 10. The mask starts at source frame 3: the first two frames have
    // none (black), then mask frames 1, 3, 5, 7.
    let mut l = sped(Keyed::Num(2.0), 0, 0, 6);
    l.mask = Some(ovs_render::compose::resolve::LayerMask {
        file: "mask.mkv".into(),
        asset_id: "k1".into(),
        from_sec: 0.1,
        to_sec: 10.0,
        invert: false,
        feather: 0.0,
        grow: 0.0,
    });
    let g = build_graph(std::slice::from_ref(&l), &opts()).unwrap();
    assert_eq!(
        g.inputs[1],
        ["-ss", "0", "-t", "0.333333", "-i", "mask.mkv"]
    );
    // (The commands hold escaped `;`: the mask's chain is cut out by its labels.)
    let mask = &g.filter[g.filter.find("[1:v]").unwrap()..g.filter.find("[m0]").unwrap() + 4];
    assert!(mask.contains("setpts@q0=expr=0/(30*TB)"), "{mask}");
    assert!(
        mask.contains(",fps=30,trim=end_frame=4,tpad=start=2:stop_mode=add:stop_duration=0.2:color=black,trim=duration=0.2,setpts=PTS-STARTPTS+0/(30*TB)[m0]"),
        "{mask}"
    );
    // A mask that reaches none of the frames shown (they are all before it) keeps nothing, and reads no file.
    let mut early = l.clone();
    if let Some(m) = early.mask.as_mut() {
        m.from_sec = 1.0;
    }
    let g = build_graph(&[early], &opts()).unwrap();
    assert_eq!(g.inputs.len(), 1);
    assert!(
        g.filter.contains(
            "color=c=black:s=16x16:r=30:d=0.2,format=gray,setpts=PTS-STARTPTS+0/(30*TB)[m0]"
        ),
        "{}",
        g.filter
    );
    // Reversed: the mask reads its own intermediate, its frame j being source frame end - 1 - j.
    let mut r = sped(Keyed::Num(-1.0), 20, 0, 6);
    r.mask = l.mask.clone();
    let mut o = opts();
    o.speed_files.insert(
        "sp".into(),
        ovs_render::compose::graph::SpeedFiles {
            clip: Some(reversed("rev.mkv", 20)),
            ..Default::default()
        },
    );
    assert!(build_graph(std::slice::from_ref(&r), &o).is_err());
    o.speed_files.get_mut("sp").unwrap().mask = Some(reversed("rev mask.mkv", 20));
    let g = build_graph(&[r], &o).unwrap();
    // Shown 19..14: mask intermediate frames 0..5.
    assert_eq!(
        g.inputs[1],
        ["-ss", "0", "-t", "0.266667", "-i", "rev mask.mkv"]
    );
}

// --- Clip speed (stage 2, Task 10): the sound of a clip with speed -------------------------------------------------

/// An audio layer with speed over timeline frames `start..end`, its map starting at source frame `from`.
fn sped_sound(speed: Keyed, from: i64, start: i64, end: i64) -> Layer {
    let mut l = sped(speed, from, start, end);
    l.kind = LayerKind::Audio;
    l
}

fn speed_sound_of(file: &str, cut: i64) -> ovs_render::compose::graph::SpeedSound {
    ovs_render::compose::graph::SpeedSound {
        file: file.into(),
        cut,
    }
}

#[test]
fn atempo_factors_are_the_fewest_equal_ones_within_half_and_double() {
    use ovs_render::speed_sound::atempo_factors;
    let close = |got: Vec<f64>, want: &[f64]| {
        assert_eq!(got.len(), want.len(), "{got:?}");
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 1e-12, "{got:?} want {want:?}");
        }
    };
    close(atempo_factors(0.1), &[0.1f64.powf(0.25); 4]);
    close(atempo_factors(2.0), &[2.0]);
    close(atempo_factors(16.0), &[2.0; 4]);
    close(atempo_factors(0.5), &[0.5]);
    close(atempo_factors(3.0), &[3f64.sqrt(); 2]);
    for s in [0.1, 0.25, 0.3, 0.75, 1.5, 2.5, 7.0, 16.0] {
        let f = atempo_factors(s);
        assert!(f.iter().all(|x| (0.5..=2.0).contains(x)), "{s}: {f:?}");
        assert!((f.iter().product::<f64>() - s).abs() < 1e-9, "{s}: {f:?}");
    }
}

#[test]
fn every_clip_with_speed_reads_its_speed_sound_from_its_place_in_the_clip() {
    let mut o = opts();
    o.range = Range { start: 32, end: 90 };
    // Constant speeds too: stretched per chunk, atempo restarts at every boundary and real sound clicks there.
    for speed in [
        Keyed::Num(2.0),
        Keyed::Num(0.5),
        Keyed::Num(-1.0),
        Keyed::Keys {
            keys: vec![key(0, 1.0, None), key(4, 0.5, None)],
        },
    ] {
        let l = sped_sound(speed, 40, 30, 36);
        assert!(
            build_graph(std::slice::from_ref(&l), &o).is_err(),
            "a clip with speed is refused without its sound"
        );
        let mut o = o.clone();
        o.speed_sounds
            .insert("sp".into(), speed_sound_of("소리 sound.wav", 0));
        let g = build_graph(std::slice::from_ref(&l), &o).unwrap();
        // The WAV starts at the clip's first frame; this chunk starts two frames in, for four frames.
        assert_eq!(
            g.inputs[0],
            ["-ss", "0.066667", "-t", "0.133333", "-i", "소리 sound.wav"]
        );
        assert_eq!(
            audio_filters(&g.filter, 0),
            [
                ovs_media::KEEP_PLACE,
                "aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo",
                "atrim=start=0:end=0.133333",
                "asetpts=PTS-STARTPTS",
            ]
        );
        // A layer of the clip cut later (a split's second piece or a sequence item's window: its map's cut is
        // larger than the clip's) reads further in.
        let mut later = l.clone();
        later.speed.as_mut().unwrap().cut = 5;
        o.speed_sounds
            .insert("sp".into(), speed_sound_of("소리 sound.wav", 2));
        let g = build_graph(&[later], &o).unwrap();
        assert_eq!(arg_after(&g.inputs[0], "-ss"), "0.166667");
        // Into the mix to the sample: frame 31 of a chunk from 0 is 49 600 samples, not 1033 ms.
        o.range = Range { start: 0, end: 90 };
        let mut at31 = l.clone();
        at31.start = 31;
        let g = build_graph(&[at31], &o).unwrap();
        assert!(
            g.filter.contains("adelay=delays=49600S:all=1[a0]"),
            "{}",
            g.filter
        );
    }
}

#[test]
fn a_speed_clips_keyed_volume_follows_its_sound_in_timeline_time() {
    // Volume keys are in source frames (key time): at 2x the fade over source frames 10..40 lasts 15 timeline
    // frames.
    let mut l = sped_sound(Keyed::Num(2.0), 10, 0, 30);
    l.volume_db = keys(vec![key(10, -30.0, None), key(40, 0.0, None)]);
    let mut o = opts();
    o.sample_rate = Some(48000.0);
    o.speed_sounds
        .insert("sp".into(), speed_sound_of("소리 sound.wav", 0));
    let g = build_graph(std::slice::from_ref(&l), &o).unwrap();
    let chain = audio_filters(&g.filter, 0);
    let at = chain
        .iter()
        .position(|c| c == "asetnsamples=n=480:p=0")
        .unwrap_or_else(|| panic!("{chain:?}"));
    // In a straight line after the sound's timestamps start at 0, to their gain: their times are timeline times.
    assert_eq!(chain[at - 1], "asetpts=PTS-STARTPTS");
    assert!(chain[at + 1].starts_with("asendcmd=c="), "{chain:?}");
    assert!(chain[at + 2].starts_with("volume@g0="), "{chain:?}");
    let text = unescape(&unescape(
        chain[at + 1].strip_prefix("asendcmd=c=").unwrap(),
    ));
    let iv = intervals(&text);
    // 0.5 s of fade in 10 ms blocks; the last change is near 0.5 s of the timeline, not 1 s.
    let last: f64 = iv.last().unwrap().0.parse().unwrap();
    assert!((last - 0.495).abs() < 0.011, "{last}");
}

#[test]
fn no_speed_sounds_keep_todays_text() {
    // An audio layer without speed is untouched by the field (conformance_graph pins the whole corpus).
    let l = {
        let mut l = layer(LayerKind::Audio, vsrc("tone.wav", None));
        l.start = 30;
        l
    };
    let mut o = opts();
    let plain = build_graph(std::slice::from_ref(&l), &o).unwrap();
    o.speed_sounds
        .insert("x".into(), speed_sound_of("other.wav", 0));
    assert_eq!(build_graph(&[l], &o).unwrap(), plain);
}

// --- Effect pages (stage 3, Task 10): an effect layer places its clip's cached span ---------------------------------

fn page_layer(start: i64, end: i64) -> Layer {
    let mut l = layer(LayerKind::Video, vsrc("a.mp4", None));
    (l.start, l.end) = (start, end);
    l.item_id = "fx".into();
    // The clip starts at timeline frame 20 with its in point at 0: its key time at the layer's first frame.
    l.key_from = Some(start - 20);
    l.pages = vec![
        serde_json::from_value(
            serde_json::json!({"id": "e1", "effect": "effects/글로우 glow.html", "on": true, "settings": {}}),
        )
        .unwrap(),
    ];
    l
}

fn effect_file(first: i64, picture: (f64, f64)) -> ovs_render::effects::EffectFile {
    ovs_render::effects::EffectFile {
        file: "C:/효과 테스트/cache/effects/span 1.mkv".into(),
        first,
        picture,
        clip_start: 20,
    }
}

#[test]
fn a_page_layer_reads_its_cached_span_in_place_of_its_source() {
    let mut l = page_layer(30, 60);
    // A mask and a colour block: the mask is in the span already, the colour is the layer's own.
    l.mask = Some(ovs_render::compose::resolve::LayerMask {
        file: "mask.mp4".into(),
        asset_id: "m".into(),
        from_sec: 0.0,
        to_sec: 0.0,
        invert: false,
        feather: 0.0,
        grow: 0.0,
    });
    l.color = Some(color(-1.0));
    let mut o = opts();
    let key = ovs_render::compose::graph::effect_use(&l);
    // The span holds clip frames from 5: the layer's first frame (clip frame 10) is its file frame 5.
    o.effect_files.insert(key, effect_file(5, (1920.0, 1080.0)));
    let g = build_graph(&[l], &o).unwrap();
    assert_eq!(
        g.inputs.len(),
        1,
        "no source and no mask input: {:?}",
        g.inputs
    );
    assert_eq!(
        g.inputs[0],
        [
            "-ss",
            "0",
            "-t",
            "1.233333",
            "-i",
            "C:/효과 테스트/cache/effects/span 1.mkv"
        ]
    );
    // On the output frame grid like every other file input: a utvideo span (.mkv) has millisecond timestamps.
    assert!(!g.filter.contains("setpts@p"), "{}", g.filter);
    assert!(!g.filter.contains("alphamerge"), "{}", g.filter);
    let names = chain_names(&g.filter, 0);
    assert_eq!(
        names,
        [
            "fps",
            "tpad",
            "trim",
            "setpts",
            "scale",
            "format",
            "colorlevels@c0",
            "scale",
            "pad",
            "setsar",
            "scale@s0",
        ],
        "{}",
        g.filter
    );
    assert!(
        g.filter.contains(
            "[0:v]fps=30:start_time=0,tpad=stop_mode=clone:stop=37,trim=start_pts=5:end_pts=37,setpts=PTS-STARTPTS+30/(30*TB),scale=flags=bicubic+accurate_rnd+full_chroma_int,format=rgba,"
        ),
        "{}",
        g.filter
    );
}

#[test]
fn a_page_layer_cut_by_the_range_reads_further_into_its_span() {
    // A chunk from frame 45: the layer's part starts at clip frame 25, file frame 20.
    let l = page_layer(30, 60);
    let mut o = opts();
    o.range = Range { start: 45, end: 90 };
    o.effect_files.insert(
        ovs_render::compose::graph::effect_use(&l),
        effect_file(5, (1920.0, 1080.0)),
    );
    let g = build_graph(&[l], &o).unwrap();
    assert_eq!(arg_after(&g.inputs[0], "-ss"), "0.4");
    assert!(
        g.filter
            .contains("[0:v]setpts=PTS+round(0.4/TB),settb=1/30000,fps=30:start_time=0.4,tpad=stop_mode=clone:stop=25,trim=start_pts=20:end_pts=37,setpts=PTS-STARTPTS+0/(30*TB),scale=flags=bicubic+accurate_rnd+full_chroma_int,format=rgba,"),
        "{}",
        g.filter
    );
}

#[test]
fn a_page_layer_without_its_cached_span_is_refused() {
    let l = page_layer(30, 60);
    let e = build_graph(&[l], &opts()).unwrap_err();
    assert_eq!(
        e,
        ovs_render::GraphError::MissingEffectFile { item: "fx".into() }
    );
    assert_eq!(e.to_string(), "no effect span for fx");
}

#[test]
fn each_use_of_a_clip_has_its_own_key() {
    // The same clip in two places (a nested sequence used twice): its layers differ by where the clip starts.
    let a = page_layer(30, 60);
    let mut b = page_layer(130, 160);
    b.key_from = Some(130 - 120);
    let mut a2 = page_layer(45, 60);
    a2.key_from = Some(45 - 20);
    use ovs_render::compose::graph::effect_use;
    assert_ne!(effect_use(&a), effect_use(&b));
    // A layer of the same use cut by a chunk keeps its key.
    assert_eq!(effect_use(&a), effect_use(&a2));
}

#[test]
fn effect_crop_turns_picture_crops_into_frame_shares() {
    use ovs_render::compose::chain::effect_crop;
    // A portrait 1080x1920 picture in a 1920x1080 frame: fitted 607.5 wide, 656.25 margin each side.
    assert_eq!(
        effect_crop([0.1, 0.0, 0.0, 0.0], (1080.0, 1920.0), (1920.0, 1080.0)),
        [0.3734375, 0.0, 0.0, 0.0]
    );
    // The full height: a top crop stays as it is; a right one is the margin plus its share.
    assert_eq!(
        effect_crop([0.0, 0.5, 0.25, 0.0], (1080.0, 1920.0), (1920.0, 1080.0)),
        [0.0, (656.25 + 303.75) / 1920.0, 0.25, 0.0]
    );
    // A picture of the frame's shape: unchanged.
    assert_eq!(
        effect_crop([0.2, 0.1, 0.3, 0.4], (640.0, 360.0), (1920.0, 1080.0)),
        [0.2, 0.1, 0.3, 0.4]
    );
}

#[test]
fn a_crop_on_a_page_layer_cuts_the_frame_share_of_the_picture() {
    let mut l = page_layer(30, 60);
    l.transform.crop_left = Some(Keyed::Num(0.1));
    let mut o = opts();
    o.effect_files.insert(
        ovs_render::compose::graph::effect_use(&l),
        effect_file(5, (1080.0, 1920.0)),
    );
    let g = build_graph(&[l], &o).unwrap();
    assert!(
        g.filter
            .contains("drawbox=x=iw*0.373438-iw:y=0:w=iw:h=ih:t=fill:color=black@0:replace=1"),
        "{}",
        g.filter
    );
}

/// Drawing the masks says how far it is and stops when told to, leaving nothing behind.
#[test]
fn writing_masks_reports_and_stops() {
    use ovs_render::compose::shapes::{MaskFile, ShapeAt, write_all_with};
    let shape = |x: f64| ShapeAt {
        kind: ovs_project::ShapeKind::Rect,
        x,
        y: 0.0,
        w: 8.0,
        h: 8.0,
        rotation: 0.0,
        feather: 0.0,
        invert: false,
        points: vec![],
    };
    let frames = (0..4).map(|i| vec![shape(i as f64)]).collect();
    let file = std::sync::Arc::new(MaskFile::new(frames, 32, 18, (1.0, 1.0)));
    let mut seen = vec![];
    let made = write_all_with(std::slice::from_ref(&file), |f| {
        seen.push(f);
        Ok(())
    });
    assert_eq!(seen, [0.0, 0.25, 0.5, 0.75]);
    assert!(file.path.is_file());
    drop(made.unwrap());
    let mut n = 0;
    let stopped = write_all_with(std::slice::from_ref(&file), |_| {
        n += 1;
        if n == 2 {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        Ok(())
    });
    assert!(stopped.is_err());
    assert_eq!(n, 2, "no picture is drawn after that");
    assert!(!file.path.exists());
}
