//! Captions with a look: drawn once each into a cached picture, laid on the video by the graph, and the same picture the
//! studio's preview shows. A caption without one goes on being written by `drawtext`.
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use chromiumoxide::cdp::browser_protocol::emulation::SetDeviceMetricsOverrideParams;
use chromiumoxide::cdp::browser_protocol::page::CaptureScreenshotParams;
use ovs_project::{CaptionAlign, CaptionLook, CaptionPlace, DEFAULT_TRANSFORM, Keyed};
use ovs_render::compose::matrix::READ;
use ovs_render::scene::{CancellationToken, SceneBrowser, scene_runtime_path};
use ovs_render::{
    CaptionFile, CaptionSizes, GraphOptions, Layer, LayerKind, LayerSource, Only, Range,
    build_graph, build_graph_on, caption_key, draw_captions,
};

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!("ovs-자막 {:08x}", fastrand::u32(..)));
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn caption(id: &str, start: i64, end: i64, text: &str, look: Option<CaptionLook>) -> Layer {
    Layer {
        kind: LayerKind::Caption,
        z: start,
        start,
        end,
        item_id: id.into(),
        source: LayerSource::Text {
            text: text.into(),
            style: "default".into(),
            look,
            words: None,
        },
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

fn opts(w: f64, h: f64, files: HashMap<String, CaptionFile>) -> GraphOptions {
    GraphOptions {
        fps: 30.0,
        width: w,
        height: h,
        range: Range { start: 0, end: 60 },
        use_proxies: false,
        scene_files: HashMap::new(),
        project_width: Some(1920.0),
        project_height: Some(1080.0),
        sample_rate: None,
        font_file: Some("C:/Windows/Fonts/malgun.ttf".into()),
        only: Some(Only::Video),
        alpha_files: Default::default(),
        speed_files: Default::default(),
        speed_sounds: Default::default(),
        effect_files: Default::default(),
        caption_files: files,
        readings: Default::default(),
        ducking: Default::default(),
        lut_files: Default::default(),
    }
}

const SIZES: CaptionSizes = CaptionSizes {
    width: 1920,
    height: 1080,
    out_width: 1280,
    out_height: 720,
};

async fn draw(layers: &[Layer], dir: &Path) -> HashMap<String, CaptionFile> {
    draw_captions(
        layers,
        dir,
        SIZES,
        &scene_runtime_path(),
        &CancellationToken::new(),
    )
    .await
    .unwrap()
}

#[test]
fn a_caption_with_a_look_is_laid_on_and_one_without_is_written_as_before() {
    let look = CaptionLook::default();
    let plain = caption("a", 0, 30, "one", None);
    let before = build_graph(
        std::slice::from_ref(&plain),
        &opts(1280.0, 720.0, HashMap::new()),
    )
    .unwrap();
    assert!(before.filter.contains("drawtext="));
    assert!(before.inputs.is_empty());

    let looked = caption("b", 30, 60, "two", Some(look.clone()));
    let layers = [plain, looked];
    let missing = build_graph(&layers, &opts(1280.0, 720.0, HashMap::new())).unwrap_err();
    assert_eq!(missing.to_string(), "no drawn caption for b");

    let file = CaptionFile {
        file: Some("C:/x/두 번째.png".into()),
        x: 200,
        y: 600,
        area: None,
        sheet: None,
    };
    let files = HashMap::from([(caption_key("two", &look), file)]);
    let g = build_graph(&layers, &opts(1280.0, 720.0, files)).unwrap();
    assert_eq!(g.inputs, [["-i", "C:/x/두 번째.png"]]);
    assert!(
        g.filter.contains(
            "[v1][l0]overlay=x=200:y=600:eof_action=repeat:enable='between(n,30,59)'[v2]"
        ),
        "{}",
        g.filter
    );
    assert!(g.filter.contains("drawtext="));
}

#[tokio::test(flavor = "multi_thread")]
async fn each_different_caption_is_drawn_once_and_kept() {
    let tmp = TempDir::new();
    let look = CaptionLook {
        size: Some(64),
        ..Default::default()
    };
    let layers = [
        caption("a", 0, 10, "같은 말", Some(look.clone())),
        caption("b", 10, 20, "같은 말", Some(look.clone())),
        caption("c", 20, 30, "다른 말", Some(look.clone())),
        caption("d", 30, 40, "  \n ", Some(look.clone())),
        caption("e", 40, 50, "같은 말", None),
    ];
    let made = draw(&layers, &tmp.0).await;
    assert_eq!(made.len(), 3);
    let one = &made[&caption_key("같은 말", &look)];
    assert_eq!((one.x % 2, one.y % 2), (0, 0));
    assert!(one.y > 540 && one.x > 400, "low and in the middle: {one:?}");
    let blank = &made[&caption_key("  \n ", &look)];
    assert_eq!(blank.file, None);
    let png = PathBuf::from(one.file.clone().unwrap());
    let stamp = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap();
    let at = stamp(&png);
    assert_eq!(draw(&layers, &tmp.0).await, made);
    assert_eq!(stamp(&png), at, "found, not drawn again");
    // The graph takes what has nothing to see too.
    build_graph(&layers, &opts(1280.0, 720.0, made)).unwrap();
}

/// The frame as 8-bit grey, `w` x `h`.
async fn grey(args: Vec<OsString>, w: usize, h: usize) -> Vec<u8> {
    let b = raw(args, "gray").await;
    assert_eq!(b.len(), w * h);
    b
}

/// One frame's bytes in `pix_fmt`.
async fn raw(args: Vec<OsString>, pix_fmt: &str) -> Vec<u8> {
    let mut a: Vec<OsString> = ["-y", "-hide_banner", "-v", "error"]
        .iter()
        .map(OsString::from)
        .collect();
    let raw = std::env::temp_dir().join(format!("ovs-grey-{:08x}.raw", fastrand::u32(..)));
    a.extend(args);
    a.extend(
        ["-frames:v", "1", "-pix_fmt", pix_fmt, "-f", "rawvideo"]
            .iter()
            .map(OsString::from),
    );
    a.push(raw.clone().into_os_string());
    ovs_media::run(&ovs_media::ffmpeg_path().unwrap(), &a, Default::default())
        .await
        .unwrap();
    let b = std::fs::read(&raw).unwrap();
    let _ = std::fs::remove_file(raw);
    b
}

/// A film with a transparent ground (ProRes 4444, GIF) keeps a drawn caption as it was drawn: its colours, how far one
/// sees through its half-transparent box, and nothing around it.
#[tokio::test(flavor = "multi_thread")]
async fn a_drawn_caption_keeps_its_transparency_on_a_transparent_ground() {
    let tmp = TempDir::new();
    let look = CaptionLook {
        background: Some("#ffcc00".into()),
        background_opacity: Some(50),
        color: Some("#2040c0".into()),
        size: Some(330),
        weight: Some(900),
        ..Default::default()
    };
    let layers = [caption("a", 0, 60, "OVS", Some(look.clone()))];
    let files = draw(&layers, &tmp.0).await;
    let at = files[&caption_key("OVS", &look)].clone();
    let (w, h) = (SIZES.out_width as usize, SIZES.out_height as usize);
    let g = build_graph_on(&layers, &opts(w as f64, h as f64, files), true).unwrap();
    let script = tmp.0.join("clear.txt");
    let filter = format!("{};{}{},format=rgba[seen]", g.filter, g.video_out, READ);
    std::fs::write(&script, filter).unwrap();
    let mut args = ovs_render::compose::graph::input_args(&g.inputs);
    args.extend(["-/filter_complex".into(), script.into_os_string()]);
    args.extend(["-map".into(), "[seen]".into()]);
    let film = raw(args, "rgba").await;
    assert_eq!(film.len(), w * h * 4);
    let png = at.file.unwrap();
    let drawn = raw(vec!["-i".into(), png.clone().into()], "rgba").await;
    let head = std::fs::read(&png).unwrap();
    let cw = u32::from_be_bytes(head[16..20].try_into().unwrap()) as usize;
    let ch = drawn.len() / 4 / cw;
    let (x0, y0) = (at.x as usize, at.y as usize);
    let of = |p: &[u8], i: usize| <[u8; 4]>::try_from(&p[i * 4..i * 4 + 4]).unwrap();

    let (mut flat, mut solid) = (0, 0);
    for y in 0..h {
        for x in 0..w {
            let seen = of(&film, y * w + x);
            if x < x0 || y < y0 || x >= x0 + cw || y >= y0 + ch {
                assert_eq!(seen[3], 0, "something at {x},{y}");
                continue;
            }
            let (cx, cy) = (x - x0, y - y0);
            let want = of(&drawn, cy * cw + cx);
            assert!(
                seen[3].abs_diff(want[3]) <= 2,
                "at {x},{y}: {seen:?}, drawn {want:?}"
            );
            // The colour has half the picture's size, and halving and doubling it mixes in what is up to 3 pixels away:
            // near an edge it is off by many levels. Compared well inside one colour: only the rounding is left there.
            let inside = (8..cw - 8).contains(&cx) && (8..ch - 8).contains(&cy);
            if want[3] < 100
                || !inside
                || (0..289).any(|n| of(&drawn, (cy + n / 17 - 8) * cw + cx + n % 17 - 8) != want)
            {
                continue;
            }
            flat += 1;
            solid += usize::from(want[3] == 255);
            assert!(
                (0..3).all(|c| seen[c].abs_diff(want[c]) <= 2),
                "at {x},{y}: {seen:?}, drawn {want:?}"
            );
        }
    }
    assert!(flat > 1000 && solid > 200, "{flat} {solid}");
}

/// The studio's preview holds the frame at the project's size and scales it to its stage: the same page script, drawn
/// that way, must show the picture the render makes, wherever the words are and however they wrap.
#[tokio::test(flavor = "multi_thread")]
async fn the_preview_and_the_render_show_the_same_caption() {
    let tmp = TempDir::new();
    let long = "이 문장은 한 줄에 다 들어가지 않을 만큼 길어서 두 줄로 나뉘어야 하고, the English part wraps as well";
    let looks = [
        CaptionLook::default(),
        CaptionLook {
            place: Some(CaptionPlace::Top),
            align: Some(CaptionAlign::Left),
            background: Some("#ffcc00".into()),
            background_opacity: Some(100),
            color: Some("#101010".into()),
            outline: Some(0),
            size: Some(72),
            width: Some(60),
            dx: Some(-90),
            dy: Some(31),
            ..Default::default()
        },
        CaptionLook {
            place: Some(CaptionPlace::Middle),
            shadow: Some(true),
            weight: Some(400),
            ..Default::default()
        },
    ];
    let (w, h) = (SIZES.out_width as usize, SIZES.out_height as usize);
    let js =
        std::fs::read_to_string(scene_runtime_path().with_file_name("caption-runtime.js")).unwrap();
    let browser = SceneBrowser::launch().await.unwrap();
    for (n, look) in looks.into_iter().enumerate() {
        // The render: the graph over its black base.
        let layers = [caption("a", 0, 60, long, Some(look.clone()))];
        let files = draw(&layers, &tmp.0).await;
        let g = build_graph(&layers, &opts(w as f64, h as f64, files)).unwrap();
        let script = tmp.0.join("graph.txt");
        std::fs::write(&script, &g.filter).unwrap();
        let mut args = ovs_render::compose::graph::input_args(&g.inputs);
        args.extend(["-/filter_complex".into(), script.into_os_string()]);
        args.extend(["-map".into(), OsString::from(&g.video_out)]);
        let rendered = grey(args, w, h).await;

        // The preview: the frame at the project's size, scaled to a stage of the output's size.
        let page = browser.new_page().await.unwrap();
        page.execute(SetDeviceMetricsOverrideParams::new(
            w as i64, h as i64, 1.0, false,
        ))
        .await
        .unwrap();
        page.evaluate(js.clone()).await.unwrap();
        let shown = serde_json::json!([long, look]);
        page.evaluate(format!(
            "globalThis.__ovsCaption(...{shown}, 1920, 1080, 1); document.documentElement.style.background = '#000'; \
             Object.assign(document.body.style, {{ transformOrigin: '0 0', transform: 'scale(' + {w} / 1920 + ')' }}); 1"
        ))
        .await
        .unwrap();
        let shot = page
            .execute(CaptureScreenshotParams::default())
            .await
            .unwrap();
        let data: &str = shot.result.data.as_ref();
        let png = tmp.0.join(format!("preview-{n}.png"));
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .unwrap();
        std::fs::write(&png, bytes).unwrap();
        let previewed = grey(vec!["-i".into(), png.into_os_string()], w, h).await;

        let lit = |p: &[u8]| {
            let on: Vec<usize> = (0..p.len()).filter(|&i| p[i] > 60).collect();
            let xs = on.iter().map(|i| i % w);
            let rows = on.iter().map(|i| i / w);
            (
                xs.clone().min().unwrap(),
                xs.max().unwrap(),
                rows.clone().min().unwrap(),
                rows.max().unwrap(),
                on.len(),
            )
        };
        let (a, b) = (lit(&rendered), lit(&previewed));
        let near = |a: usize, b: usize| a.abs_diff(b) <= 2;
        assert!(
            near(a.0, b.0) && near(a.1, b.1) && near(a.2, b.2) && near(a.3, b.3),
            "look {n}: the render covers {a:?}, the preview {b:?}"
        );
        let off = rendered
            .iter()
            .zip(&previewed)
            .filter(|(a, b)| a.abs_diff(**b) > 64)
            .count();
        assert!(
            off * 20 < a.4,
            "look {n}: {off} of {} lit pixels differ",
            a.4
        );
    }
    browser.close().await;
}
