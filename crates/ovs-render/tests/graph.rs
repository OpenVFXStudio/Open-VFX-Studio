//! Ports of the `buildGraph`, presets and loudness cases of packages/render/test/graph.test.ts.
use std::collections::HashMap;

use ovs_project::{AssetKind, BlurKind, BlurRegion, DEFAULT_TRANSFORM, Keyed, Transform};
use ovs_render::compose::graph::{GraphOptions, Only, build_graph, escape_filter_text};
use ovs_render::compose::presets::{LoudnessMeasured, PRESETS, loudness_args, preset};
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
        color: None,
        effects: vec![],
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
    assert!(g.filter.contains("adelay=500|500"));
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
    let oh = |q| {
        sized(y, None, 1920, 1080, q)
            .video_args("libopenh264")
            .unwrap()
            .join(" ")
    };
    assert!(oh(Quality::High).contains("-b:v 24M") && oh(Quality::Small).contains("-b:v 8M"));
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
    assert_eq!(PRESETS.len(), 3);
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
        y.video_args("libopenh264").unwrap().join(" "),
        "-c:v libopenh264 -b:v 16M -pix_fmt yuv420p"
    );
    assert!(preset("vimeo").is_none());
}

#[test]
fn builds_loudnorm() {
    assert_eq!(loudness_args(None), "loudnorm=I=-14:TP=-1:LRA=11");
    let m = LoudnessMeasured {
        i: -20.0,
        tp: -3.0,
        lra: 5.0,
        thresh: -30.0,
        offset: 0.5,
    };
    let a = loudness_args(Some(&m));
    assert!(a.contains("measured_I=-20"));
    assert_eq!(
        a,
        "loudnorm=I=-14:TP=-1:LRA=11:measured_I=-20:measured_TP=-3:measured_LRA=5:measured_thresh=-30:offset=0.5:linear=true"
    );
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
    // source then mask: the mask starts where the source does, in source time (2 s − its 1 s start).
    assert!(has(&g.inputs[0], "src.mp4"));
    assert_eq!(
        g.inputs[1],
        ["-ss", "1", "-t", "1", "-i", "mask.mkv"]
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
    for f in ["fps=30", "setpts=PTS-STARTPTS+30/(30*TB)"] {
        assert!(src.contains(f) && mask.contains(f), "{f}\n{src}\n{mask}");
    }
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
    assert!(g.filter.contains("format=gray,erosion,fps"), "{}", g.filter);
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
    assert!(g.filter.contains("[v2]format=yuv420p[vout]"));
    // No input file for a blur.
    assert_eq!(g.inputs.len(), 1);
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
    assert!(f.contains("[v6]format=yuv420p[vout]"), "{f}");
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
    assert!(g.filter.contains("[v0]format=yuv420p[vout]"));
    let thin = blur(10.0, 10.0, 1.0, 500.0, BlurKind::Blur, 10.0);
    let g = build_graph(&[thin], &opts()).unwrap();
    assert!(
        g.filter.contains("crop=w=2:h=500:x=10:y=10,"),
        "{}",
        g.filter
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
