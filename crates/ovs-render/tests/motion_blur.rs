//! Motion blur in transitions: what the preview's stage draws (`apps/studio/src/preview/CutStage.tsx`, its markup
//! written to `conformance/cut/motion-blur.json` by `apps/studio/test/motion-blur.test.tsx`, which fails when it is out
//! of date) against the render's own film of the same transition; and that nothing changes without it.
use std::sync::Arc;

use crate::color_parity::{prerequisites, repo_root};
use crate::cuts::{Dir, Film, H, W, asset, clip, film, into, made, options, project};
use base64::Engine;
use ovs_project::{AssetKind, Item, State};
use ovs_render::compose::graph::Only;
use ovs_render::scene::{SceneBrowser, SceneRenderReq, render_scene};
use ovs_render::{Range, build_graph, resolve_timeline};
use serde_json::{Value, json};

/// Two pictures with fine and plain parts, as files.
async fn pictures(dir: &Dir) -> [String; 2] {
    let one = ["-frames:v", "1"];
    [
        made(dir, "a.png", &format!("testsrc2=s={W}x{H}"), &one).await,
        made(dir, "b.png", &format!("mandelbrot=s={W}x{H}"), &one).await,
    ]
}

/// The two pictures with this transition over frames 8..20.
fn across([a, b]: &[String; 2], kind: &str, settings: &Value) -> (State, String) {
    let mut first = clip("a", 0, "a", (0, 14));
    first.transition = Some(into("b", kind, 12, settings));
    let second = clip("b", 14, "b", (0, 14));
    project(
        vec![
            asset("a", a, AssetKind::Image, 300),
            asset("b", b, AssetKind::Image, 300),
        ],
        vec![Item::Clip(first), Item::Clip(second)],
        vec![],
    )
}

/// How bright each pixel is: the film's colour has half the size.
fn bright(px: &[u8]) -> Vec<f64> {
    px.as_chunks::<3>()
        .0
        .iter()
        .map(|p| 0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2]))
        .collect()
}

/// The mean difference, and the one 99 of 100 pixels are under.
fn apart(a: &[f64], b: &[f64]) -> (f64, f64) {
    let mut d: Vec<f64> = a.iter().zip(b).map(|(a, b)| (a - b).abs()).collect();
    d.sort_by(f64::total_cmp);
    (
        d.iter().sum::<f64>() / d.len() as f64,
        d[d.len() * 99 / 100],
    )
}

/// Every case as the stage draws it, one frame each.
async fn stage(dir: &Dir, cases: &[Value], pictures: &[String; 2]) -> Film {
    let css = std::fs::read_to_string(repo_root().join("apps/studio/src/styles/cuts.css")).unwrap();
    let data = pictures.each_ref().map(|p| {
        let png = base64::engine::general_purpose::STANDARD.encode(std::fs::read(p).unwrap());
        format!("data:image/png;base64,{png}")
    });
    let html = format!(
        r#"<!doctype html>
<html><head><meta charset="utf-8"><style>{css}
.case {{ position: absolute; inset: 0; width: {W}px; height: {H}px; overflow: hidden; isolation: isolate; background: #000; }}
.case img {{ position: absolute; inset: 0; }}</style></head>
<body style="margin:0;background:#000">
<script>
const CASES = {cases};
const PICTURES = {data};
const all = CASES.map((c, i) => {{
  const el = document.createElement('div');
  el.className = 'case';
  el.innerHTML = c.markup.replaceAll('ovs-cut-0', 'c' + i);
  for (const [k, side] of ['from', 'to'].entries()) {{
    const img = new Image();
    img.src = PICTURES[k];
    img.style.transform = 'scale(' + c[side] + ')';
    el.querySelector('[data-side=' + side + ']').append(img);
  }}
  document.body.append(el);
  return el;
}});
const show = (f) => all.forEach((el, i) => (el.style.zIndex = i === f ? 1 : 0));
window.__ovs = {{
  ready: Promise.all([...document.images].map((i) => i.decode())).then(() => new Promise((r) => setTimeout(r, 200))).then(() => show(0)),
  durationInFrames: CASES.length,
  seek: async (f) => show(f),
  setProps: async () => {{}},
}};
</script>
</body></html>
"#,
        cases = serde_json::to_string(cases).unwrap(),
        data = serde_json::to_string(&data).unwrap(),
    );
    let root = &dir.0;
    std::fs::create_dir_all(root.join("scenes")).unwrap();
    std::fs::write(root.join("scenes/stage.html"), html).unwrap();
    let browser = Arc::new(SceneBrowser::launch_gpu(false).await.unwrap());
    let n = cases.len();
    let mut r = SceneRenderReq::new(
        root,
        "scenes/stage.html",
        30.0,
        W as u32,
        H as u32,
        n as u32,
    );
    r.alpha = false;
    r.pages = Some(1);
    r.browser = Some(browser.clone());
    r.out_file = Some(root.join("stage.mov"));
    let out = render_scene(r).await.unwrap();
    if let Ok(b) = Arc::try_unwrap(browser) {
        b.close().await;
    }
    let raw = root.join("stage.rgb");
    let to = [
        "-y".into(),
        "-hide_banner".into(),
        "-i".into(),
        out.out_file.clone().into_os_string(),
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "rgb24".into(),
        raw.clone().into_os_string(),
    ];
    let ran = ovs_media::run(&ovs_media::ffmpeg_path().unwrap(), &to, Default::default()).await;
    assert!(ran.is_ok(), "{ran:?}");
    let px = std::fs::read(raw).unwrap();
    assert_eq!(px.len(), W * H * 3 * n);
    Film(px)
}

fn frame(f: &Film, n: usize) -> Vec<f64> {
    let size = W * H * 3;
    bright(&f.0[n * size..(n + 1) * size])
}

#[tokio::test(flavor = "multi_thread")]
async fn the_previews_motion_blur_matches_the_render() {
    prerequisites();
    let file = repo_root().join("conformance/cut/motion-blur.json");
    let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let dir = Dir::new();
    let pictures = pictures(&dir).await;
    let shown = stage(&dir, &cases, &pictures).await;
    let mut failures = vec![];
    for (i, c) in cases.iter().enumerate() {
        let (kind, settings) = (c["kind"].as_str().unwrap(), &c["settings"]);
        let at = 8 + c["frame"].as_i64().unwrap();
        // From the middle of the transition, as a chunk of the render may start.
        let one = |settings: Value| {
            let (state, seq) = across(&pictures, kind, &settings);
            let dir = &dir;
            async move { frame(&film(dir, &state, &seq, at - 1, at + 1).await, 1) }
        };
        let mine = one(settings.clone()).await;
        let mut without = settings.clone();
        without.as_object_mut().unwrap().remove("motionBlur");
        let sharp = one(without).await;
        let (mean, p99) = apart(&mine, &frame(&shown, i));
        let blurred = apart(&mine, &sharp).0;
        let line = format!(
            "{kind} {settings} frame {}: mean {mean:.2} p99 {p99:.1}; blurred by {blurred:.2}",
            c["frame"]
        );
        eprintln!("{line}");
        if mean > 3.5 || p99 > 24.0 || blurred < 0.3 {
            failures.push(line);
        }
    }
    assert!(
        failures.is_empty(),
        "the preview's motion blur differs from the render's:\n{}",
        failures.join("\n")
    );
}

/// The film of a zoom whole and from its middle on: every frame gets its own sizes.
#[tokio::test(flavor = "multi_thread")]
async fn a_zoom_with_motion_blur_is_the_same_wherever_the_film_starts() {
    let dir = Dir::new();
    let pictures = pictures(&dir).await;
    let settings = json!({ "amount": 200, "motionBlur": 100 });
    let (state, seq) = across(&pictures, "zoom", &settings);
    let whole = film(&dir, &state, &seq, 6, 22).await;
    let rest = film(&dir, &state, &seq, 13, 22).await;
    for n in 0..9 {
        let (mean, p99) = apart(&frame(&whole, 7 + n), &frame(&rest, n));
        assert!(mean < 0.3 && p99 < 3.0, "frame {n}: {mean} {p99}");
    }
}

#[test]
fn without_motion_blur_the_filters_are_what_they_were() {
    let pictures = ["a.png".to_string(), "b.png".to_string()];
    for kind in ["push", "wipe", "zoom", "whip"] {
        let graph = |settings: Value| {
            let (state, seq) = across(&pictures, kind, &settings);
            let layers = resolve_timeline(&state, &seq, Range { start: 0, end: 28 }, "").unwrap();
            build_graph(&layers, &options(0, 28, Only::Video))
                .unwrap()
                .filter
        };
        let was = graph(json!(null));
        assert_eq!(graph(json!({ "motionBlur": 0 })), was, "{kind}");
        assert!(!was.contains("scale@ta"), "{kind}: {was}");
        let with = graph(json!({ "motionBlur": 50 }));
        assert_ne!(with, was, "{kind}");
        assert_eq!(with.contains("scale@ta"), kind == "zoom", "{kind}: {with}");
    }
}
