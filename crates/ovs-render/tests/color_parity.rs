//! Task 14 (keyframes and native looks, stage 1): the preview grades colour and draws the flash wash through one WebGL
//! shader (`apps/studio/src/preview/grade.frag`); the render does it with ffmpeg filters (`compose/color.rs`, the
//! wash's `drawbox` in `compose/chain.rs`). This renders one test chart both ways, with the same values, and compares
//! the pictures: the shader file itself, read from the studio's source, in the bundled chrome-headless-shell (WebGL on
//! SwiftShader, the same on any PC) through `render_scene`, and the render's own filter text in ffmpeg.
//!
//! Needs what `render_scene.rs` needs: `pnpm fetch:chrome`, the scene runtime build and `OVS_FFMPEG`/`OVS_FFPROBE`.
//! A missing prerequisite fails with a hint, never a silent skip.
use base64::Engine;
use ovs_render::compose::chain::wash_filter;
use ovs_render::compose::color::{ColorUse, color_filters};
use ovs_render::compose::values::{FrameValues, NEUTRAL, Wash};
use ovs_render::scene::{SceneBrowser, SceneRenderReq, chrome_platform, render_scene};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

/// The chart's size, and its two halves: `testsrc2` on the left, grey and colour ramps on the right.
pub(crate) const W: usize = 256;
pub(crate) const H: usize = 256;
pub(crate) const HALF: usize = W / 2;

/// Pass marks per channel, in 8-bit levels: the mean absolute difference and its 99th percentile.
pub(crate) const MEAN_MAX: f64 = 2.5;
pub(crate) const P99_MAX: u8 = 8;

pub(crate) fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

pub(crate) fn prerequisites() {
    let runtime = repo_root().join("packages/scene/dist/scene-runtime.js");
    assert!(
        runtime.is_file(),
        "scene runtime not found at {}: run `pnpm --filter @ovs/scene build` first",
        runtime.display()
    );
    if std::env::var_os("OVS_CHROME").is_none() {
        let plat = chrome_platform().expect("no chrome-headless-shell build for this platform");
        let exe = if cfg!(windows) {
            "chrome-headless-shell.exe"
        } else {
            "chrome-headless-shell"
        };
        let shell = repo_root()
            .join(".cache/chrome-headless-shell")
            .join(plat)
            .join(exe);
        assert!(
            shell.is_file(),
            "chrome-headless-shell not found at {}: run `pnpm fetch:chrome` first",
            shell.display()
        );
    }
    ovs_media::ffmpeg_path().expect("ffmpeg not found: set OVS_FFMPEG");
}

/// A value set: a name for the output and the values one frame of a clip carries.
pub(crate) struct Set {
    pub(crate) name: &'static str,
    pub(crate) v: FrameValues,
}

fn set(name: &'static str, f: impl FnOnce(&mut FrameValues)) -> Set {
    let mut v = NEUTRAL;
    f(&mut v);
    Set { name, v }
}

/// Every control alone at its ends, two mixes, a red flash, and nothing (what capture alone costs).
pub(crate) fn sets() -> Vec<Set> {
    vec![
        set("identity", |_| {}),
        set("exposure -3", |v| v.exposure = -3.0),
        set("exposure +3", |v| v.exposure = 3.0),
        set("contrast -1", |v| v.contrast = -1.0),
        set("contrast +1", |v| v.contrast = 1.0),
        set("saturation -1", |v| v.saturation = -1.0),
        set("saturation +1", |v| v.saturation = 1.0),
        set("temperature -1", |v| v.temperature = -1.0),
        set("temperature +1", |v| v.temperature = 1.0),
        set("vibrance -1", |v| v.vibrance = -1.0),
        set("vibrance +1", |v| v.vibrance = 1.0),
        set("exposure +1, contrast -0.5", |v| {
            v.exposure = 1.0;
            v.contrast = -0.5;
        }),
        set("temperature +0.6, saturation -0.4, vibrance 0.5", |v| {
            v.temperature = 0.6;
            v.saturation = -0.4;
            v.vibrance = 0.5;
        }),
        set("red wash 0.4", |v| {
            v.washes = vec![Wash {
                color: "#ff0000".into(),
                amount: 0.4,
            }]
        }),
    ]
}

/// HSV (h in turns) to 8-bit RGB.
fn hsv(h: f64, s: f64, v: f64) -> [u8; 3] {
    let h6 = (h.rem_euclid(1.0)) * 6.0;
    let c = v * s;
    let x = c * (1.0 - ((h6 % 2.0) - 1.0).abs());
    let (r, g, b) = match h6 as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r, g, b].map(|n| ((n + m) * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// The right half of the chart as raw rgb24: a grey ramp (black at the top, white at the bottom) and a hue sweep that
/// goes from white to full colour in its upper half and from full colour to black in its lower half.
fn ramps() -> Vec<u8> {
    let mut px = Vec::with_capacity(HALF * H * 3);
    for y in 0..H {
        for x in 0..HALF {
            let rgb = if x < 32 {
                [y as u8; 3]
            } else {
                let h = (x - 32) as f64 / (HALF - 32) as f64;
                if y < H / 2 {
                    hsv(h, y as f64 / (H / 2 - 1) as f64, 1.0)
                } else {
                    hsv(h, 1.0, 1.0 - (y - H / 2) as f64 / (H / 2) as f64)
                }
            };
            px.extend_from_slice(&rgb);
        }
    }
    px
}

pub(crate) fn ffmpeg() -> Command {
    let mut c = Command::new(ovs_media::ffmpeg_path().unwrap());
    c.args(["-hide_banner", "-v", "error", "-y"]);
    c
}

pub(crate) fn run(mut c: Command) -> Vec<u8> {
    let out = c.output().unwrap();
    assert!(
        out.status.success(),
        "ffmpeg failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// The chart as PNG: a `testsrc2` frame beside the ramps.
pub(crate) fn make_chart(dir: &Path) -> PathBuf {
    let raw = dir.join("ramps.rgb");
    std::fs::write(&raw, ramps()).unwrap();
    let png = dir.join("chart.png");
    let mut c = ffmpeg();
    c.args(["-f", "lavfi", "-i"])
        .arg(format!("testsrc2=s={HALF}x{H}:r=1"))
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-s"])
        .arg(format!("{HALF}x{H}"))
        .arg("-i")
        .arg(&raw)
        .args([
            "-filter_complex",
            "[0:v]format=rgb24[a];[a][1:v]hstack=inputs=2,format=rgb24",
            "-frames:v",
            "1",
        ])
        .arg(&png);
    run(c);
    png
}

/// The render's filters for these values on one input, as the full chain writes them: the colour filters it uses,
/// then each wash.
fn render_filters(v: &FrameValues) -> Vec<String> {
    let mut f = color_filters(v, 0, ColorUse::of([v]));
    for (n, w) in v.washes.iter().enumerate() {
        f.push(wash_filter(0, n, w));
    }
    f
}

/// The chart through the render's filters (in RGBA, as the chain runs them), as raw rgb24.
pub(crate) fn ffmpeg_graded(chart: &Path, v: &FrameValues) -> (Vec<u8>, String) {
    let mut chain = vec!["format=rgba".to_string()];
    chain.extend(render_filters(v));
    chain.push("format=rgb24".into());
    let text = chain.join(",");
    let mut c = ffmpeg();
    c.arg("-i").arg(chart).arg("-vf").arg(&text).args([
        "-frames:v",
        "1",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "pipe:1",
    ]);
    let px = run(c);
    assert_eq!(px.len(), W * H * 3, "{text}");
    (px, text)
}

/// `#rrggbb` as three 0..1 numbers (white when it is not a colour, as the render reads it).
fn rgb01(c: &str) -> [f64; 3] {
    let ok = c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|h| h.is_ascii_hexdigit());
    let hex = if ok { &c[1..] } else { "ffffff" };
    [0, 2, 4].map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap() as f64 / 255.0)
}

/// The scene: the chart (a data URL) drawn through `grade.frag` on a W×H canvas, frame `f` with value set `f`. The
/// uniforms are set as `GradedMedia` sets them: the user's values, and up to four washes.
fn scene_html(chart_png: &[u8], frag: &str, sets: &[Set]) -> String {
    let chart = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(chart_png)
    );
    let values: Vec<_> = sets
        .iter()
        .map(|s| {
            json!({
                "exposure": s.v.exposure,
                "contrast": s.v.contrast,
                "saturation": s.v.saturation,
                "temperature": s.v.temperature,
                "vibrance": s.v.vibrance,
                "washes": s.v.washes.iter().map(|w| json!({ "rgb": rgb01(&w.color), "amount": w.amount })).collect::<Vec<_>>(),
            })
        })
        .collect();
    format!(
        r#"<!doctype html>
<html><head><meta charset="utf-8"></head>
<body style="margin:0;background:#000">
<canvas id="c" width="{W}" height="{H}" style="display:block;width:{W}px;height:{H}px"></canvas>
<script>
const FRAG = {frag};
const SETS = {sets};
const VERT = 'attribute vec2 aPos; varying vec2 vUv; void main() {{ vUv = vec2(aPos.x * 0.5 + 0.5, 0.5 - aPos.y * 0.5); gl_Position = vec4(aPos, 0.0, 1.0); }}';
const canvas = document.getElementById('c');
const gl = canvas.getContext('webgl', {{ preserveDrawingBuffer: true, premultipliedAlpha: false, antialias: false }});
function shader(type, src) {{
  const s = gl.createShader(type);
  gl.shaderSource(s, src);
  gl.compileShader(s);
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s));
  return s;
}}
const prog = gl.createProgram();
gl.attachShader(prog, shader(gl.VERTEX_SHADER, VERT));
gl.attachShader(prog, shader(gl.FRAGMENT_SHADER, FRAG));
gl.linkProgram(prog);
if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(prog));
gl.useProgram(prog);
const buf = gl.createBuffer();
gl.bindBuffer(gl.ARRAY_BUFFER, buf);
gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
const aPos = gl.getAttribLocation(prog, 'aPos');
gl.enableVertexAttribArray(aPos);
gl.vertexAttribPointer(aPos, 2, gl.FLOAT, false, 0, 0);
const tex = gl.createTexture();
gl.bindTexture(gl.TEXTURE_2D, tex);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL, gl.NONE);
const u = (n) => gl.getUniformLocation(prog, n);
function draw(v) {{
  gl.viewport(0, 0, {W}, {H});
  gl.uniform1i(u('uImage'), 0);
  gl.uniform1f(u('uExposure'), v.exposure);
  gl.uniform1f(u('uContrast'), v.contrast);
  gl.uniform1f(u('uSaturation'), v.saturation);
  gl.uniform1f(u('uTemperature'), v.temperature);
  gl.uniform1f(u('uVibrance'), v.vibrance);
  const colors = new Float32Array(12), amounts = new Float32Array(4);
  v.washes.slice(0, 4).forEach((w, i) => {{ colors.set(w.rgb, i * 3); amounts[i] = w.amount; }});
  gl.uniform3fv(u('uWashColor'), colors);
  gl.uniform1fv(u('uWashAmount'), amounts);
  gl.uniform1i(u('uWashes'), Math.min(4, v.washes.length));
  gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
  gl.finish();
}}
const img = new Image();
const ready = new Promise((res, rej) => {{
  img.onload = () => {{
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, img);
    draw(SETS[0]);
    res();
  }};
  img.onerror = () => rej(new Error('chart did not load'));
}});
img.src = {chart};
window.__ovs = {{
  ready,
  durationInFrames: SETS.length,
  seek: async (f) => draw(SETS[f]),
  setProps: async () => {{}},
}};
</script>
</body></html>
"#,
        frag = serde_json::to_string(frag).unwrap(),
        sets = serde_json::to_string(&values).unwrap(),
        chart = serde_json::to_string(&chart).unwrap(),
    )
}

/// Per channel (R, G, B): the mean absolute difference and its 99th percentile.
pub(crate) fn compare(a: &[u8], b: &[u8]) -> [(f64, u8); 3] {
    [0, 1, 2].map(|c| {
        let mut d: Vec<u8> = a
            .iter()
            .zip(b)
            .skip(c)
            .step_by(3)
            .map(|(x, y)| x.abs_diff(*y))
            .collect();
        let mean = d.iter().map(|&n| n as f64).sum::<f64>() / d.len() as f64;
        d.sort_unstable();
        let p99 = d[((d.len() as f64 * 0.99).ceil() as usize).max(1) - 1];
        (mean, p99)
    })
}

pub(crate) struct TempDir(pub(crate) PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn preview_shader_matches_the_render_colour() {
    prerequisites();
    let frag_file = repo_root().join("apps/studio/src/preview/grade.frag");
    let frag = std::fs::read_to_string(&frag_file)
        .unwrap_or_else(|e| panic!("the preview shader {}: {e}", frag_file.display()));
    let tmp = TempDir(std::env::temp_dir().join(format!(
        "ovs-color-parity-{}-{:08x}",
        std::process::id(),
        fastrand::u32(..)
    )));
    let proj = tmp.0.join("색 비교 프로젝트");
    std::fs::create_dir_all(proj.join("scenes")).unwrap();
    let chart = make_chart(&tmp.0);
    let sets = sets();
    std::fs::write(
        proj.join("scenes/grade.html"),
        scene_html(&std::fs::read(&chart).unwrap(), &frag, &sets),
    )
    .unwrap();

    // WebGL on the CPU (SwiftShader): the same pixels on any PC.
    let browser = Arc::new(SceneBrowser::launch_gpu(false).await.unwrap());
    let mut r = SceneRenderReq::new(
        &proj,
        "scenes/grade.html",
        30.0,
        W as u32,
        H as u32,
        sets.len() as u32,
    );
    r.alpha = false;
    r.pages = Some(1);
    r.browser = Some(browser.clone());
    r.out_file = Some(tmp.0.join("shader.mov"));
    let out = render_scene(r).await.unwrap();
    if let Ok(b) = Arc::try_unwrap(browser) {
        b.close().await;
    }
    let mut c = ffmpeg();
    c.arg("-i")
        .arg(&out.out_file)
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"]);
    let shader = run(c);
    assert_eq!(shader.len(), W * H * 3 * sets.len());

    let mut failures = vec![];
    for (i, s) in sets.iter().enumerate() {
        let (render, text) = ffmpeg_graded(&chart, &s.v);
        let preview = &shader[i * W * H * 3..(i + 1) * W * H * 3];
        let stats = compare(&render, preview);
        let line = format!(
            "{:<52} R mean {:.2} p99 {:>2} | G mean {:.2} p99 {:>2} | B mean {:.2} p99 {:>2}",
            s.name, stats[0].0, stats[0].1, stats[1].0, stats[1].1, stats[2].0, stats[2].1
        );
        eprintln!("{line}");
        // Every set, the identity one too (it measures what capturing the page costs), passes the same marks.
        if stats.iter().any(|&(m, p)| m > MEAN_MAX || p > P99_MAX) {
            failures.push(format!("{line}\n    render: {text}"));
        }
    }
    assert!(
        failures.is_empty(),
        "the preview's colour differs from the render's (mean ≤ {MEAN_MAX}, p99 ≤ {P99_MAX}):\n{}",
        failures.join("\n")
    );
}
