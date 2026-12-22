//! The word being said in a caption: the render shows what the preview shows, word by word, and a long video with every
//! word lit up stays cheap: one picture file and one input for a caption, however many words it has. And captions without a
//! look, which the preview shows as the render writes them.
use std::collections::HashMap;
use std::path::PathBuf;

use base64::Engine as _;
use chromiumoxide::cdp::browser_protocol::emulation::SetDeviceMetricsOverrideParams;
use chromiumoxide::cdp::browser_protocol::page::CaptureScreenshotParams;
use ovs_project::{CaptionLook, CaptionSpoken, CaptionWord, Item, State, TrackKind};
use ovs_render::caption_sheet::Sheet;
use ovs_render::scene::{CancellationToken, SceneBrowser, scene_runtime_path};
use ovs_render::{
    CaptionFile, CaptionSizes, GraphOptions, LayerKind, Only, Range, build_graph, chunk_ranges,
    draw_captions, key_of, resolve_timeline,
};

use crate::common::{setup, track};

const W: usize = 320;
const H: usize = 180;

fn opts(range: Range, files: HashMap<String, CaptionFile>) -> GraphOptions {
    GraphOptions {
        fps: 30.0,
        width: W as f64,
        height: H as f64,
        range,
        use_proxies: false,
        scene_files: HashMap::new(),
        project_width: Some(W as f64),
        project_height: Some(H as f64),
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

/// Captions one after the other on one track, `each` frames long, their words a third of that apart.
fn spoken(lines: &[(&[&str], CaptionLook)], each: i64) -> (State, String) {
    let (state, id) = setup();
    let mut project = state.project.clone();
    (project.width, project.height) = (W as i64, H as i64);
    let mut t = track("c1", TrackKind::Caption, "Captions", false, vec![]);
    for (i, (words, look)) in lines.iter().enumerate() {
        let n = words.len() as i64;
        let word = |(k, w): (usize, &&str)| CaptionWord {
            text: w.to_string(),
            start: (k as i64 + 1) * each / (n + 1),
            end: (k as i64 + 2) * each / (n + 1),
        };
        let words: Vec<_> = words.iter().enumerate().map(word).collect();
        let item = serde_json::json!({
            "id": format!("k{i}"), "type": "caption", "version": 1, "start": i as i64 * each, "duration": each,
            "text": ovs_project::caption_words::text_of(&words), "style": "default", "look": look, "words": words,
        });
        t.items.push(serde_json::from_value::<Item>(item).unwrap());
    }
    let mut seq = state.sequences[&id].clone();
    seq.tracks = vec![t];
    (State::new(project, vec![seq]), id)
}

/// How far two pictures are apart, in all their levels.
fn apart(a: &[u8], b: &[u8]) -> u64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(a, b)| a.abs_diff(*b) as u64).sum()
}

async fn ffmpeg(args: Vec<std::ffi::OsString>, raw: &PathBuf) -> Vec<u8> {
    let mut all: Vec<std::ffi::OsString> = ["-y", "-v", "error"].map(Into::into).to_vec();
    all.extend(args);
    all.extend(["-pix_fmt", "rgb24", "-f", "rawvideo"].map(Into::into));
    all.push(raw.clone().into_os_string());
    ovs_media::run(&ovs_media::ffmpeg_path().unwrap(), &all, Default::default())
        .await
        .unwrap();
    std::fs::read(raw).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_word_is_lit_when_it_is_said_in_the_render_as_in_the_preview() {
    let dir = std::env::temp_dir().join(format!("ovs-words-{:08x}", fastrand::u32(..)));
    std::fs::create_dir_all(&dir).unwrap();
    let look = |spoken, reveal, outline| CaptionLook {
        spoken: Some(spoken),
        reveal: Some(reveal),
        outline: Some(outline),
        size: Some(30),
        ..Default::default()
    };
    let lines: [(&[&str], CaptionLook); 3] = [
        (
            &["오늘은", " 정말", " good"],
            look(CaptionSpoken::Color, false, 3),
        ),
        (
            &["今日は", "とても", "いい"],
            look(CaptionSpoken::Box, true, 0),
        ),
        (
            &["One", " bigger", " word"],
            look(CaptionSpoken::Size, false, 2),
        ),
    ];
    let each = 12;
    let (state, id) = spoken(&lines, each);
    let range = Range {
        start: 0,
        end: each * 3,
    };
    let layers = resolve_timeline(&state, &id, range, "").unwrap();
    let (w, h) = (W as u32, H as u32);
    let sizes = CaptionSizes {
        width: w,
        height: h,
        out_width: w,
        out_height: h,
    };
    let cancel = CancellationToken::new();
    let runtime = scene_runtime_path();
    let files = draw_captions(&layers, &dir, sizes, &runtime, &cancel);
    let files = files.await.unwrap();
    assert_eq!(files.len(), 3);
    let again = draw_captions(&layers, &dir, sizes, &runtime, &cancel);
    assert_eq!(again.await.unwrap(), files, "kept, not drawn again");
    let g = build_graph(&layers, &opts(range, files)).unwrap();
    assert_eq!(g.inputs.len(), 3, "one input for a caption");
    let script = dir.join("graph.txt");
    std::fs::write(&script, &g.filter).unwrap();
    let mut args = ovs_render::compose::graph::input_args(&g.inputs);
    args.extend(["-/filter_complex".into(), script.into_os_string()]);
    args.extend(["-map", &g.video_out, "-frames:v", "36"].map(Into::into));
    let film = ffmpeg(args, &dir.join("film.raw")).await;
    let size = W * H * 3;
    assert_eq!(film.len(), size * 36);

    let js = scene_runtime_path().with_file_name("caption-runtime.js");
    let js = std::fs::read_to_string(js).unwrap();
    let browser = SceneBrowser::launch().await.unwrap();
    let page = browser.new_page().await.unwrap();
    let stage = SetDeviceMetricsOverrideParams::new(W as i64, H as i64, 1.0, false);
    page.execute(stage).await.unwrap();
    page.evaluate(js).await.unwrap();
    let mut sheet: Vec<u8> = vec![];
    for (i, (words, look)) in lines.iter().enumerate() {
        let mut shown = vec![];
        for at in -1..3 {
            let call = serde_json::json!([words.concat(), look, W, H, 1, words, at]);
            let call = format!(
                "globalThis.__ovsCaption(...{call}); document.documentElement.style.background = '#000'; 1"
            );
            page.evaluate(call).await.unwrap();
            let shot = page.execute(CaptureScreenshotParams::default()).await;
            let shot = shot.unwrap();
            let data: &str = shot.result.data.as_ref();
            let png = dir.join("preview.png");
            let bytes = base64::engine::general_purpose::STANDARD.decode(data);
            std::fs::write(&png, bytes.unwrap()).unwrap();
            shown.push(ffmpeg(vec!["-i".into(), png.into()], &dir.join("preview.raw")).await);
        }
        // The frame a word begins at and the last one before the next: its own picture, and no other word's.
        for frame in 0..each as usize {
            let state = frame / 3;
            let n = i * each as usize + frame;
            let film = &film[n * size..(n + 1) * size];
            let far: Vec<u64> = shown.iter().map(|s| apart(film, s)).collect();
            let nearest = (0..4).min_by_key(|k| far[*k]).unwrap();
            assert_eq!(nearest, state, "caption {i}, frame {frame}: {far:?}");
            let other = (0..4).filter(|k| *k != state).map(|k| far[k]).min();
            assert!(
                far[state] * 5 < other.unwrap() * 4,
                "caption {i}, frame {frame}: {far:?}"
            );
            if frame % 3 == 0 {
                sheet.extend_from_slice(film);
            }
        }
    }
    browser.close().await;
    if let Some(keep) = std::env::var_os("OVS_KEEP_PICTURES") {
        std::fs::write(PathBuf::from(keep).join("words-320x2160.rgb"), sheet).unwrap();
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Ten minutes with 1500 words, each lit when it is said: what it takes to draw and to put together.
#[test]
fn ten_minutes_of_words_take_a_picture_and_an_input_for_each_caption() {
    let look = CaptionLook {
        spoken: Some(CaptionSpoken::Color),
        ..Default::default()
    };
    let texts: Vec<[String; 6]> = (0..250)
        .map(|i| ["So", " here", " is", " line", " number", &format!(" {i}")].map(String::from))
        .collect();
    let texts: Vec<Vec<&str>> = texts
        .iter()
        .map(|w| w.iter().map(String::as_str).collect())
        .collect();
    let lines: Vec<(&[&str], CaptionLook)> =
        texts.iter().map(|t| (t.as_slice(), look.clone())).collect();
    let (state, id) = spoken(&lines, 72);
    let total = 250 * 72;
    assert_eq!(total, 600 * 30);
    let all = resolve_timeline(
        &state,
        &id,
        Range {
            start: 0,
            end: total,
        },
        "",
    )
    .unwrap();
    let drawn = |l: &ovs_render::Layer| {
        let sheet = Sheet {
            each: 90,
            states: 7,
            more: vec![],
        };
        let file = CaptionFile {
            file: Some(format!("C:/a project/cache/captions/{}.png", l.item_id)),
            x: 20,
            y: 130,
            area: None,
            sheet: Some(sheet),
        };
        (key_of(&l.source).unwrap(), file)
    };
    let files: HashMap<_, _> = all.iter().map(drawn).collect();
    assert_eq!(
        files.len(),
        250,
        "a picture for each caption, not for each word"
    );
    let spans: Vec<(i64, i64)> = all
        .iter()
        .filter(|l| l.kind == LayerKind::Caption)
        .map(|l| (l.start, l.end))
        .collect();
    let (mut most, mut longest) = (0, 0);
    let ranges = chunk_ranges(total, 1800, &spans, 24, 30);
    for range in &ranges {
        let layers = resolve_timeline(&state, &id, *range, "").unwrap();
        let g = build_graph(&layers, &opts(*range, files.clone())).unwrap();
        most = most.max(g.inputs.len());
        longest = longest.max(g.filter.len());
    }
    assert_eq!((ranges.len(), most), (20, 13));
    assert!(longest < 6000, "{longest} letters of filters");
}

/// Captions of older projects, on a track without a look: what the preview shows is what the export makes, and one wider
/// than the picture wraps in both. One that fits is written as it always was.
#[tokio::test(flavor = "multi_thread")]
async fn a_caption_without_a_look_is_the_same_in_the_preview_and_wraps_when_it_is_too_wide() {
    let dir = std::env::temp_dir().join(format!("ovs-plain-{:08x}", fastrand::u32(..)));
    std::fs::create_dir_all(&dir).unwrap();
    let texts = [
        "Good gypsy 안녕",
        "one\nlonger line",
        "This one is far too long for the picture",
    ];
    let (mut state, id) = spoken(&[], 1);
    (state.project.width, state.project.height) = (640, 360);
    let item = |(i, text): (usize, &&str)| {
        let line = serde_json::json!({"id": format!("k{i}"), "type": "caption", "version": 1, "start": i, "duration": 1, "text": text, "style": "default"});
        serde_json::from_value::<Item>(line).unwrap()
    };
    let track = &mut state.sequences.get_mut(&id).unwrap().tracks[0];
    track.items = texts.iter().enumerate().map(item).collect();
    let range = Range { start: 0, end: 3 };
    let sizes = CaptionSizes {
        width: 640,
        height: 360,
        out_width: 640,
        out_height: 360,
    };
    let mut layers = resolve_timeline(&state, &id, range, "").unwrap();
    assert!(ovs_render::wrap_plain(&mut layers, sizes));
    let cancel = CancellationToken::new();
    let runtime = scene_runtime_path();
    let files = draw_captions(&layers, &dir, sizes, &runtime, &cancel);
    let files = files.await.unwrap();
    assert_eq!(files.len(), 1, "only the one that is too wide is drawn");
    let mut o = opts(range, files);
    (o.width, o.height) = (640.0, 360.0);
    (o.project_width, o.project_height) = (Some(640.0), Some(360.0));
    let g = build_graph(&layers, &o).unwrap();
    assert_eq!(g.filter.matches("drawtext").count(), 2);
    let script = dir.join("graph.txt");
    std::fs::write(&script, &g.filter).unwrap();
    let mut args = ovs_render::compose::graph::input_args(&g.inputs);
    args.extend(["-/filter_complex".into(), script.into_os_string()]);
    args.extend(["-map", &g.video_out, "-frames:v", "3"].map(Into::into));
    let film = ffmpeg(args, &dir.join("film.raw")).await;

    let js = scene_runtime_path().with_file_name("caption-runtime.js");
    let browser = SceneBrowser::launch().await.unwrap();
    let page = browser.new_page().await.unwrap();
    let stage = SetDeviceMetricsOverrideParams::new(640, 360, 1.0, false);
    page.execute(stage).await.unwrap();
    page.evaluate(std::fs::read_to_string(js).unwrap())
        .await
        .unwrap();
    let mut kept = vec![];
    for (i, text) in texts.iter().enumerate() {
        let call = serde_json::json!([text, null, 640, 360, 1]);
        let call = format!(
            "globalThis.__ovsCaption(...{call}); document.documentElement.style.background = '#000'; 1"
        );
        page.evaluate(call).await.unwrap();
        let shot = page.execute(CaptureScreenshotParams::default()).await;
        let shot = shot.unwrap();
        let data: &str = shot.result.data.as_ref();
        let png = dir.join("preview.png");
        let bytes = base64::engine::general_purpose::STANDARD.decode(data);
        std::fs::write(&png, bytes.unwrap()).unwrap();
        let preview = ffmpeg(vec!["-i".into(), png.into()], &dir.join("preview.raw")).await;
        let size = 640 * 360 * 3;
        let export = &film[i * size..(i + 1) * size];
        kept.extend_from_slice(export);
        kept.extend_from_slice(&preview);
        let (a, b) = (ink(export, 640), ink(&preview, 640));
        assert!(
            a.iter().zip(&b).all(|(a, b)| a.abs_diff(*b) <= 3),
            "{text}: export {a:?}, preview {b:?}"
        );
        assert!(a[0] > 0 && a[1] < 639, "{text} is inside: {a:?}");
    }
    browser.close().await;
    if let Some(keep) = std::env::var_os("OVS_KEEP_PICTURES") {
        std::fs::write(PathBuf::from(keep).join("plain-640x2160.rgb"), kept).unwrap();
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Where the white of a picture is: left, right, top, bottom.
fn ink(rgb: &[u8], width: usize) -> [usize; 4] {
    let mut at = [usize::MAX, 0, usize::MAX, 0];
    for (i, _) in rgb.chunks(3).enumerate().filter(|(_, p)| p[1] > 110) {
        let (x, y) = (i % width, i / width);
        at = [at[0].min(x), at[1].max(x), at[2].min(y), at[3].max(y)];
    }
    at
}
