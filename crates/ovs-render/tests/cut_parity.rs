//! Cutting a picture out: a clip's chroma key is a shader in the preview (`apps/studio/src/preview/key.frag`) and
//! ffmpeg filters in the render (`compose/key.rs`); a drawn mask is an SVG mask in the preview (`preview/shapes.tsx`)
//! and a picture the render draws itself (`compose/shapes.rs`). Each is drawn both ways here, laid over one grey, and
//! compared. What the preview passes on (the key's numbers, the mask's markup) is written to `conformance/cut/` by
//! `apps/studio/test/cut.test.ts`, which fails when it is out of date.
use crate::color_parity::*;
use base64::Engine;
use ovs_project::{Chroma, Keyed, Shape};
use ovs_render::compose::key::key_filters;
use ovs_render::compose::shapes::{ShapeAt, draw};
use ovs_render::scene::{SceneBrowser, SceneRenderReq, render_scene};
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;

/// The grey everything is laid over.
const BEHIND: u8 = 0x60;

fn corpus(name: &str) -> Vec<Value> {
    let file = repo_root().join("conformance/cut").join(name);
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

fn temp(name: &str) -> TempDir {
    let t = TempDir(std::env::temp_dir().join(format!(
        "ovs-{name}-{}-{:08x}",
        std::process::id(),
        fastrand::u32(..)
    )));
    std::fs::create_dir_all(t.0.join("scenes")).unwrap();
    t
}

/// `n` frames of a page, as raw rgb24. WebGL runs on the CPU: the same pixels on any PC.
async fn page(dir: &Path, html: String, n: usize) -> Vec<u8> {
    std::fs::write(dir.join("scenes/cut.html"), html).unwrap();
    let browser = Arc::new(SceneBrowser::launch_gpu(false).await.unwrap());
    let mut r = SceneRenderReq::new(dir, "scenes/cut.html", 30.0, W as u32, H as u32, n as u32);
    r.alpha = false;
    r.pages = Some(1);
    r.browser = Some(browser.clone());
    r.out_file = Some(dir.join("page.mov"));
    let out = render_scene(r).await.unwrap();
    if let Ok(b) = Arc::try_unwrap(browser) {
        b.close().await;
    }
    let mut c = ffmpeg();
    c.arg("-i")
        .arg(&out.out_file)
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]);
    let px = run(c);
    assert_eq!(px.len(), W * H * 3 * n);
    px
}

/// The left half: a green screen that gets darker downwards, a skin-coloured disc with a soft edge and a glass of half
/// green on it. The right half: the same on blue, with grey and colour ramps.
fn screen(dir: &Path) -> std::path::PathBuf {
    let mut px = Vec::with_capacity(W * H * 3);
    let mix = |a: [f64; 3], b: [f64; 3], t: f64| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
    for y in 0..H {
        for x in 0..W {
            let left = x < HALF;
            let u = (x % HALF) as f64;
            let v = y as f64;
            let dark = 1.0 - 0.45 * v / H as f64;
            let back = if left {
                [30.0, 200.0, 50.0]
            } else {
                [25.0, 60.0, 210.0]
            }
            .map(|c| c * dark);
            let disc = ((u - 64.0).hypot(v - 90.0) - 40.0) / 6.0;
            let mut c = mix([224.0, 172.0, 140.0], back, disc.clamp(0.0, 1.0));
            if (20.0..108.0).contains(&u) && (150.0..190.0).contains(&v) {
                c = mix(back, [235.0, 235.0, 240.0], 0.5);
            }
            if v >= 216.0 {
                let r = u * 2.0;
                c = if v < 236.0 {
                    [r, r, r]
                } else {
                    [r, 255.0 - r, 128.0]
                };
            }
            px.extend(c.map(|c| c.round() as u8));
        }
    }
    let raw = dir.join("screen.rgb");
    std::fs::write(&raw, px).unwrap();
    let png = dir.join("screen.png");
    let mut c = ffmpeg();
    c.args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-s"])
        .arg(format!("{W}x{H}"))
        .arg("-i")
        .arg(&raw)
        .args(["-frames:v", "1"])
        .arg(&png);
    run(c);
    png
}

fn over_grey(px: &[u8]) -> Vec<u8> {
    px.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            let a = p[3] as f64 / 255.0;
            [p[0], p[1], p[2]].map(|c| (c as f64 * a + BEHIND as f64 * (1.0 - a)).round() as u8)
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_previews_chroma_key_matches_the_render() {
    prerequisites();
    let keys = corpus("keys.json");
    let tmp = temp("key-parity");
    let chart = screen(&tmp.0);
    let frag =
        std::fs::read_to_string(repo_root().join("apps/studio/src/preview/key.frag")).unwrap();
    let png = base64::engine::general_purpose::STANDARD.encode(std::fs::read(&chart).unwrap());
    let html = format!(
        r#"<!doctype html>
<html><head><meta charset="utf-8"></head>
<body style="margin:0;background:rgb({BEHIND},{BEHIND},{BEHIND})">
<canvas id="c" width="{W}" height="{H}" style="display:block"></canvas>
<script>
const KEYS = {keys};
const VERT = 'attribute vec2 aPos; varying vec2 vUv; void main() {{ vUv = vec2(aPos.x * 0.5 + 0.5, 0.5 - aPos.y * 0.5); gl_Position = vec4(aPos, 0.0, 1.0); }}';
const gl = document.getElementById('c').getContext('webgl', {{ preserveDrawingBuffer: true, premultipliedAlpha: false, antialias: false }});
const prog = gl.createProgram();
for (const [type, src] of [[gl.VERTEX_SHADER, VERT], [gl.FRAGMENT_SHADER, {frag}]]) {{
  const s = gl.createShader(type);
  gl.shaderSource(s, src);
  gl.compileShader(s);
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s));
  gl.attachShader(prog, s);
}}
gl.linkProgram(prog);
if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(prog));
gl.useProgram(prog);
gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
const aPos = gl.getAttribLocation(prog, 'aPos');
gl.enableVertexAttribArray(aPos);
gl.vertexAttribPointer(aPos, 2, gl.FLOAT, false, 0, 0);
gl.bindTexture(gl.TEXTURE_2D, gl.createTexture());
for (const k of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, k, gl.NEAREST);
for (const k of [gl.TEXTURE_WRAP_S, gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D, k, gl.CLAMP_TO_EDGE);
gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL, gl.NONE);
const u = (n) => gl.getUniformLocation(prog, n);
const show = (f) => {{
  const k = KEYS[f].numbers;
  gl.uniform1i(u('uImage'), 0);
  gl.uniform2f(u('uTexel'), 1 / {W}, 1 / {H});
  gl.uniform2f(u('uKey'), k.u, k.v);
  gl.uniform1f(u('uSimilarity'), k.similarity);
  gl.uniform1f(u('uBlend'), k.blend);
  gl.uniform1i(u('uSpillOf'), k.spillOf === 'green' ? 1 : k.spillOf === 'blue' ? 2 : 0);
  gl.uniform1f(u('uSpill'), k.spill);
  gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  gl.finish();
}};
const img = new Image();
img.src = 'data:image/png;base64,{png}';
window.__ovs = {{
  ready: img.decode().then(() => {{
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, img);
    show(0);
  }}),
  durationInFrames: KEYS.length,
  seek: async (f) => show(f),
  setProps: async () => {{}},
}};
</script>
</body></html>
"#,
        keys = serde_json::to_string(&keys).unwrap(),
        frag = serde_json::to_string(&frag).unwrap(),
    );
    let shown = page(&tmp.0, html, keys.len()).await;

    let mut failures = vec![];
    for (i, k) in keys.iter().enumerate() {
        let c: Chroma = serde_json::from_value(k["chroma"].clone()).unwrap();
        let mut parts = vec!["[0:v]format=rgba[in]".to_string()];
        parts.extend(key_filters(&c, 0, "in", "out"));
        let text = parts.join(";");
        let mut cmd = ffmpeg();
        cmd.arg("-i")
            .arg(&chart)
            .args(["-filter_complex", &text, "-map", "[out]"])
            .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "rgba"])
            .arg("pipe:1");
        let cut = run(cmd);
        let gone = cut.as_chunks::<4>().0.iter().filter(|p| p[3] < 16).count();
        let whole = c.range == 0.0 && c.edge == 0.0;
        assert!(whole || gone > 1000, "{}: only {gone} pixels go", k["name"]);
        let stats = compare(&over_grey(&cut), &shown[i * W * H * 3..(i + 1) * W * H * 3]);
        let line = format!("{:<40} {stats:.2?}", k["name"].as_str().unwrap());
        eprintln!("{line}");
        if stats.iter().any(|&(m, p)| m > MEAN_MAX || p > P99_MAX) {
            failures.push(format!("{line}\n    render: {text}"));
        }
    }
    assert!(
        failures.is_empty(),
        "the preview's chroma key differs from the render's (mean ≤ {MEAN_MAX}, p99 ≤ {P99_MAX}):\n{}",
        failures.join("\n")
    );
}

fn still(s: Shape) -> ShapeAt {
    let or0 = |v: &Option<Keyed>| v.as_ref().map_or(0.0, |v| v.at(0.0));
    ShapeAt {
        kind: s.kind,
        x: s.x.at(0.0),
        y: s.y.at(0.0),
        w: s.w.at(0.0),
        h: s.h.at(0.0),
        rotation: or0(&s.rotation),
        feather: or0(&s.feather),
        invert: s.invert,
        points: s.points.unwrap_or_default(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_previews_drawn_masks_match_the_render() {
    prerequisites();
    let sets = corpus("shapes.json");
    let tmp = temp("shapes-parity");
    // Each set's picture is `w`×`h` project pixels, shown at the chart's size.
    let html = format!(
        r#"<!doctype html>
<html><head><meta charset="utf-8"></head>
<body style="margin:0;background:#000">
<div id="s" style="position:absolute"></div>
<div id="a" style="position:absolute;left:0;top:0;width:{W}px;height:{H}px;background:#fff"></div>
<script>
const SETS = {sets};
const show = (f) => {{
  document.getElementById('s').innerHTML = '<svg width="0" height="0">' + SETS[f].markup + '</svg>';
  const a = document.getElementById('a');
  a.style.mask = 'none';
  a.offsetWidth;
  a.style.mask = 'url(#m)';
}};
window.__ovs = {{
  ready: Promise.resolve().then(() => show(0)),
  durationInFrames: SETS.length,
  seek: async (f) => show(f),
  setProps: async () => {{}},
}};
</script>
</body></html>
"#,
        sets = serde_json::to_string(&sets).unwrap()
    );
    let shown = page(&tmp.0, html, sets.len()).await;

    let mut failures = vec![];
    for (i, s) in sets.iter().enumerate() {
        let shapes: Vec<Shape> = serde_json::from_value(s["shapes"].clone()).unwrap();
        let shapes: Vec<ShapeAt> = shapes.into_iter().map(still).collect();
        let k = (
            W as f64 / s["w"].as_f64().unwrap(),
            H as f64 / s["h"].as_f64().unwrap(),
        );
        let mine: Vec<u8> = draw(&shapes, W, H, k)
            .iter()
            .flat_map(|&v| [v; 3])
            .collect();
        let stats = compare(&mine, &shown[i * W * H * 3..(i + 1) * W * H * 3]);
        let line = format!("{:<40} {stats:.2?}", s["name"].as_str().unwrap());
        eprintln!("{line}");
        // An edge crosses few pixels: the two may weigh the ones it runs through a little differently.
        if stats.iter().any(|&(m, p)| m > 1.0 || p > 16) {
            failures.push(line);
        }
    }
    assert!(
        failures.is_empty(),
        "the preview's drawn masks differ from the render's:\n{}",
        failures.join("\n")
    );
}
