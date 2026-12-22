//! An adjustment clip changes the picture beneath it with one SVG filter on the page's backdrop in the preview
//! (`apps/studio/src/preview/adjust.ts`) and with the render's colour filters in ffmpeg. This draws color_parity's chart
//! both ways, with the same values, and compares the pictures. The filters' text is the preview's own, written to
//! `conformance/adjust/filters.json` by `apps/studio/test/adjust.test.ts`, which fails when it is out of date.
use crate::color_parity::*;
use base64::Engine;
use ovs_render::scene::{SceneBrowser, SceneRenderReq, render_scene};
use std::sync::Arc;

/// A LUT is brought down to curves and a matrix for the filter (colour/lutFit.ts), which cannot turn a single hue. The
/// chart is mostly full colours, which count for little in the fit, and its LUT mixes channels with one another: it
/// measured 9.7 and 33 at most. On muted colours it is a level or two (apps/studio/test/lutFit.test.ts). On a clip of its
/// own the preview draws the LUT itself.
const LUT_MEAN_MAX: f64 = 10.5;
const LUT_P99_MAX: u8 = 35;

/// One colour only goes by a table of 33 points a side in the render and by its sums in 8-bit steps here
/// (colour/pickFilter.ts). With a soft edge that is nothing to see; without one the few pixels right on the border fall
/// on this side or that, by all that the grade does (measured: 2.2 and 80 on a chart that is all ramps).
const HARD_MEAN_MAX: f64 = 3.0;
const HARD_P99_MAX: u8 = 100;

#[tokio::test(flavor = "multi_thread")]
async fn the_previews_adjustment_filter_matches_the_render() {
    prerequisites();
    let file = repo_root().join("conformance/adjust/filters.json");
    let filters: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let sets = sets();
    let names: Vec<_> = sets.iter().map(|s| s.name).collect();
    let theirs: Vec<_> = filters
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, theirs, "{} and color_parity's sets", file.display());

    let tmp = TempDir(std::env::temp_dir().join(format!(
        "ovs-adjust-parity-{}-{:08x}",
        std::process::id(),
        fastrand::u32(..)
    )));
    std::fs::create_dir_all(tmp.0.join("scenes")).unwrap();
    let chart = make_chart(&tmp.0);
    let lut_file = tmp.0.join("look.cube");
    std::fs::write(&lut_file, lut().for_ffmpeg()).unwrap();
    let lut_path = lut_file.to_string_lossy().replace('\\', "/");
    let png = base64::engine::general_purpose::STANDARD.encode(std::fs::read(&chart).unwrap());
    let html = format!(
        r#"<!doctype html>
<html><head><meta charset="utf-8"></head>
<body style="margin:0;background:#000">
<img id="c" src="data:image/png;base64,{png}" style="position:absolute;left:0;top:0;width:{W}px;height:{H}px">
<svg width="0" height="0" style="position:absolute"><filter id="f" x="0" y="0" width="100%" height="100%" color-interpolation-filters="sRGB"></filter></svg>
<div id="a" style="position:absolute;left:0;top:0;width:{W}px;height:{H}px"></div>
<script>
const FILTERS = {filters};
const show = (f) => {{
  document.getElementById('f').innerHTML = FILTERS[f].filter;
  const a = document.getElementById('a');
  a.style.backdropFilter = 'none';
  a.offsetWidth;
  a.style.backdropFilter = FILTERS[f].filter ? 'url(#f)' : 'none';
}};
window.__ovs = {{
  ready: document.getElementById('c').decode().then(() => show(0)),
  durationInFrames: FILTERS.length,
  seek: async (f) => show(f),
  setProps: async () => {{}},
}};
</script>
</body></html>
"#,
        filters = serde_json::to_string(&filters).unwrap()
    );
    std::fs::write(tmp.0.join("scenes/adjust.html"), html).unwrap();

    let browser = Arc::new(SceneBrowser::launch_gpu(false).await.unwrap());
    let mut r = SceneRenderReq::new(
        &tmp.0,
        "scenes/adjust.html",
        30.0,
        W as u32,
        H as u32,
        sets.len() as u32,
    );
    r.alpha = false;
    r.pages = Some(1);
    r.browser = Some(browser.clone());
    r.out_file = Some(tmp.0.join("filter.mov"));
    let out = render_scene(r).await.unwrap();
    if let Ok(b) = Arc::try_unwrap(browser) {
        b.close().await;
    }
    let mut c = ffmpeg();
    c.arg("-i")
        .arg(&out.out_file)
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]);
    let page = run(c);
    assert_eq!(page.len(), W * H * 3 * sets.len());

    let mut failures = vec![];
    for (i, s) in sets.iter().enumerate() {
        let (render, text) = ffmpeg_graded(&chart, &s.v, &lut_path);
        let stats = compare(&render, &page[i * W * H * 3..(i + 1) * W * H * 3]);
        let line = format!("{:<52} {stats:.2?}", s.name);
        eprintln!("{line}");
        // A LUT is brought down to curves and a matrix (colour/lutFit.ts): near, not the same.
        let has_lut = s.v.grade.as_ref().is_some_and(|g| g.lut.is_some());
        let (mean, p99) = if s.v.pick.as_ref().is_some_and(|p| p.edge == 0.0) {
            (HARD_MEAN_MAX, HARD_P99_MAX)
        } else if has_lut {
            (LUT_MEAN_MAX, LUT_P99_MAX)
        } else {
            (MEAN_MAX, P99_MAX)
        };
        if stats.iter().any(|&(m, p)| m > mean || p > p99) {
            failures.push(format!("{line}\n    render: {text}"));
        }
    }
    assert!(
        failures.is_empty(),
        "the preview's adjustment differs from the render's (mean ≤ {MEAN_MAX}, p99 ≤ {P99_MAX}):\n{}",
        failures.join("\n")
    );
}
