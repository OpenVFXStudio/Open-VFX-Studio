//! Task 10: the sandboxed Chrome scene renderer. Ports `packages/render/test/renderScene.test.ts` (9 cases) plus the
//! Chrome lookup, the sandbox's path rules, dynamic `import()` escapes and the missing-Chrome error.
//!
//! The render tests use the bundled chrome-headless-shell from the dev cache (`pnpm fetch:chrome`), ffmpeg/ffprobe
//! from `OVS_FFMPEG`/`OVS_FFPROBE`, and the prebuilt scene runtime. P24: a missing prerequisite fails with a hint,
//! never a silent skip.
use ovs_render::scene::{
    CancellationToken, RenderError, SCENE_PAGE_URL, SceneRenderReq, chrome_platform,
    project_file_for, render_scene, resolve_chrome, stable_stringify, system_chrome_paths,
};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

/// Each render test launches its own Chrome; cap how many run at once so timing assertions stay meaningful.
static CHROMES: Semaphore = Semaphore::const_new(3);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

/// P24: the prerequisites of a real render, checked loudly.
fn prerequisites() {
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
    ovs_media::ffprobe_path().expect("ffprobe not found: set OVS_FFPROBE");
}

struct TempDir(PathBuf);
impl TempDir {
    /// `<tmp>/ovs-t10-<rand>/<name>`: `name` may hold spaces and Korean (Review Focus 2).
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir()
            .join(format!(
                "ovs-t10-{}-{:08x}",
                std::process::id(),
                fastrand::u32(..)
            ))
            .join(name);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
    fn path(&self) -> &Path {
        &self.0
    }
    fn outer(&self) -> &Path {
        self.0.parent().unwrap()
    }
    fn write(&self, rel: &str, text: &str) {
        let f = self.0.join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.outer());
    }
}

const COUNTER: &str = r#"import { useFrame } from '@ovs/scene'

export const meta = { transparent: true }

export default function Scene({ label = 'f' }: { label?: string }) {
  const frame = useFrame()
  return (
    <>
    <div style={{ position: 'absolute', left: 200, top: 300, width: 100, height: 100, background: '#f00' }} />
    <div style={{ position: 'absolute', left: 40, top: 40, fontSize: 120, color: 'white', fontFamily: 'sans-serif' }}>
      {label}
      {frame}
    </div>
    </>
  )
}
"#;

const BROKEN: &str = r#"import { useFrame } from '@ovs/scene'

export default function Scene() {
  const frame = useFrame()
  if (frame === 7) throw new Error('boom at 7')
  return <div style={{ color: 'white' }}>{frame}</div>
}
"#;

const PLAIN: &str = r#"<!doctype html>
<html><body style="margin:0;background:transparent">
<div id="box" style="width:100px;height:100px;background:red"></div>
<script>
  window.__ovs = {
    ready: Promise.resolve(),
    durationInFrames: 10,
    seek: async (f) => { document.getElementById('box').style.marginLeft = f * 10 + 'px' },
    setProps: async () => {},
  }
</script>
</body></html>
"#;

/// The TS suite's project: `ovs 렌더 …`; here under `내 영상 프로젝트` (Review Focus 2). Scenes live inside it (P25).
fn render_project() -> TempDir {
    let t = TempDir::new("내 영상 프로젝트");
    t.write("scenes/counter.tsx", COUNTER);
    t.write("scenes/broken.tsx", BROKEN);
    t.write("scenes/plain.html", PLAIN);
    t
}

/// TS `base(src, props, frames, w, h)`: layout = output size unless a test overrides it.
fn base(
    proj: &Path,
    src: &str,
    props: serde_json::Value,
    frames: u32,
    w: u32,
    h: u32,
) -> SceneRenderReq {
    let mut r = SceneRenderReq::new(proj, src, 30.0, w, h, frames);
    r.props = props;
    r
}

fn frames_of(file: &Path) -> u32 {
    let out = Command::new(ovs_media::ffprobe_path().unwrap())
        .args([
            "-v",
            "error",
            "-count_frames",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=nb_read_frames",
            "-of",
            "json",
        ])
        .arg(file)
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    v["streams"][0]["nb_read_frames"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

fn pix_fmt(file: &Path) -> String {
    let out = Command::new(ovs_media::ffprobe_path().unwrap())
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=pix_fmt",
            "-of",
            "json",
        ])
        .arg(file)
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    v["streams"][0]["pix_fmt"].as_str().unwrap().to_string()
}

fn rgba_frame0(file: &Path, w: usize, h: usize) -> Vec<u8> {
    let out = Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(file)
        .args([
            "-pix_fmt",
            "rgba",
            "-f",
            "rawvideo",
            "-frames:v",
            "1",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert_eq!(
        out.stdout.len(),
        w * h * 4,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn cache_files(proj: &Path) -> Vec<String> {
    std::fs::read_dir(proj.join("cache").join("scenes"))
        .map(|d| {
            d.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------------------------
// renderScene.test.ts › renderScene
// ---------------------------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn renders_a_tsx_scene_to_alpha_prores_caches_and_invalidates_on_props() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    let o = || base(proj, "scenes/counter.tsx", json!({}), 3, 1280, 720);

    let mut r = o();
    r.out_file = Some(proj.join("a.mov"));
    let a = render_scene(r).await.unwrap();
    assert!(!a.cached);
    assert_eq!(frames_of(&a.out_file), 3);
    assert!(
        pix_fmt(&a.out_file).contains('a'),
        "{}",
        pix_fmt(&a.out_file)
    );
    let px = rgba_frame0(&a.out_file, 1280, 720);
    let alpha_at = |x: usize, y: usize| px[(y * 1280 + x) * 4 + 3];
    assert_eq!(alpha_at(2, 2), 0);
    assert!(alpha_at(250, 350) > 0);
    assert_eq!(
        ovs_media::probe(&a.out_file).await.unwrap().width,
        Some(1280)
    );

    // Again: from the cache, without a frame drawn.
    let mut r = o();
    r.out_file = Some(proj.join("a.mov"));
    let drawn = Arc::new(AtomicUsize::new(0));
    let d = drawn.clone();
    r.on_progress = Some(Box::new(move |_| {
        d.fetch_add(1, Ordering::Relaxed);
    }));
    let b = render_scene(r).await.unwrap();
    assert!(b.cached);
    assert_eq!(drawn.load(Ordering::Relaxed), 0);

    let mut r = o();
    r.props = json!({ "label": "x" });
    r.out_file = Some(proj.join("c.mov"));
    let c = render_scene(r).await.unwrap();
    assert!(!c.cached);
    assert_ne!(c.out_file, a.out_file);
    let movs = cache_files(proj)
        .into_iter()
        .filter(|f| f.ends_with(".mov"))
        .count();
    assert_eq!(movs, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn returns_the_cache_path_without_out_file_copies_with_it_and_treats_key_order_as_equal_props()
 {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    let r1 = render_scene(base(
        proj,
        "scenes/counter.tsx",
        json!({"a": 1, "b": 2}),
        3,
        320,
        180,
    ))
    .await
    .unwrap();
    assert!(
        r1.out_file.starts_with(proj.join("cache").join("scenes")),
        "{}",
        r1.out_file.display()
    );
    let mut r = base(
        proj,
        "scenes/counter.tsx",
        json!({"b": 2, "a": 1}),
        3,
        320,
        180,
    );
    r.out_file = Some(proj.join("copy").join("x.mov"));
    let r2 = render_scene(r).await.unwrap();
    assert_eq!(r2.out_file, proj.join("copy").join("x.mov"));
    assert!(r2.cached);
    assert!(r2.out_file.is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn aborts_promptly_mid_render_and_leaves_no_output() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    let cancel = CancellationToken::new();
    let mut r = base(
        proj,
        "scenes/counter.tsx",
        json!({"abort": 1}),
        600,
        320,
        180,
    );
    r.cancel = Some(cancel.clone());
    r.on_progress = Some(Box::new(move |f| {
        if f > 0.0 {
            cancel.cancel();
        }
    }));
    let t0 = Instant::now();
    let err = render_scene(r).await.unwrap_err();
    assert!(matches!(err, RenderError::Cancelled), "{err:?}");
    assert!(err.to_string().contains("abort"), "{err}");
    assert!(t0.elapsed() < Duration::from_secs(20), "{:?}", t0.elapsed());
    let parts: Vec<_> = cache_files(proj)
        .into_iter()
        .filter(|f| f.contains("part"))
        .collect();
    assert!(parts.is_empty(), "{parts:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_with_scene_error_carrying_the_frame_leaving_no_partial_output() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    let mut r = base(proj, "scenes/broken.tsx", json!({}), 12, 320, 180);
    r.out_file = Some(proj.join("b.mov"));
    let err = render_scene(r).await.unwrap_err();
    match &err {
        RenderError::Scene { frame, message } => {
            assert_eq!(*frame, 7);
            assert!(message.contains("boom"), "{message}");
        }
        other => panic!("expected a SceneError, got {other:?}"),
    }
    assert_eq!(err.code(), "SceneError");
    let parts: Vec<_> = cache_files(proj)
        .into_iter()
        .filter(|f| f.ends_with(".mov") && f.contains("part"))
        .collect();
    assert!(parts.is_empty(), "{parts:?}");
    assert!(!proj.join("b.mov").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn renders_a_hand_written_html_scene() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    let mut r = base(proj, "scenes/plain.html", json!({}), 10, 320, 180);
    r.out_file = Some(proj.join("p.mov"));
    let r = render_scene(r).await.unwrap();
    assert_eq!(frames_of(&r.out_file), 10);
}

/// A scene opens only as fast as its fonts arrive (`open_when_ready.js`; with late ones: packages/scene/test).
#[tokio::test(flavor = "multi_thread")]
async fn a_scene_measures_its_text_in_its_own_font_from_its_first_line_on() {
    prerequisites();
    let Some(font) = [
        "C:/Windows/Fonts/impact.ttf",
        "/System/Library/Fonts/Supplemental/Impact.ttf",
    ]
    .iter()
    .find(|f| Path::new(f).is_file()) else {
        return;
    };
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    std::fs::copy(font, t.path().join("scenes/own.ttf")).unwrap();
    t.write(
        "scenes/measured.html",
        r#"<!doctype html><html><head><style>@font-face { font-family: Own; src: url(own.ttf) }
html { background: red } #x { font: 40px Own, monospace }</style></head><body><span id="x">iiiiiiii</span><script>
const once = x.offsetWidth
ovs.onFrame(() => { if (document.fonts.check('40px Own') && x.offsetWidth === once) document.documentElement.style.background = 'lime' })
</script></body></html>"#,
    );
    // One that drives the page itself opens the same way.
    t.write(
        "scenes/measured-own.html",
        r#"<!doctype html><html><head><style>@font-face { font-family: Own; src: url(/scenes/own.ttf) }
html { background: red } #x { font: 40px Own, monospace }</style></head><body><span id="x">iiiiiiii</span><script>
const once = x.offsetWidth
window.__ovs = { ready: document.fonts.ready, seek: async () => { if (document.fonts.check('40px Own') && x.offsetWidth === once) document.documentElement.style.background = 'lime' } }
</script></body></html>"#,
    );
    for scene in ["measured", "measured-own"] {
        let mut r = base(
            t.path(),
            &format!("scenes/{scene}.html"),
            json!({}),
            3,
            640,
            360,
        );
        r.out_file = Some(t.path().join(format!("{scene}.mov")));
        let r = render_scene(r).await.unwrap();
        let px = rgba_frame0(&r.out_file, 640, 360);
        let at = (300 * 640 + 600) * 4;
        assert!(
            px[at] < 60 && px[at + 1] > 190,
            "{scene}: {:?}",
            &px[at..at + 4]
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn r37_lays_out_at_the_layout_project_size_and_scales_to_the_output_size() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    // counter.tsx draws a 100x100 red box at (200, 300) in layout pixels.
    let mut r = base(proj, "scenes/counter.tsx", json!({"r37": 1}), 2, 1280, 720);
    r.out_width = 320;
    r.out_height = 180;
    let r = render_scene(r).await.unwrap();
    assert_eq!(
        ovs_media::probe(&r.out_file).await.unwrap().width,
        Some(320)
    );
    let px = rgba_frame0(&r.out_file, 320, 180);
    let at = |x: usize, y: usize| px[(y * 320 + x) * 4..(y * 320 + x) * 4 + 4].to_vec();
    let inside = at(62, 87); // (200..300, 300..400) / 4
    assert!(inside[3] > 200, "{inside:?}");
    assert!(inside[0] > 200, "{inside:?}");
    // Right of the scaled box: it would be red if laid out at 320 px.
    assert_eq!(at(90, 87)[3], 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn r37_the_single_frame_path_renders_only_the_requested_frames() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    // broken.tsx throws at frame 7: starting at 8 never seeks there.
    let mut r = base(proj, "scenes/broken.tsx", json!({}), 12, 320, 180);
    r.start_frame = 8;
    r.frames = Some(2);
    let r = render_scene(r).await.unwrap();
    assert_eq!(frames_of(&r.out_file), 2);
    let mut one = base(proj, "scenes/counter.tsx", json!({}), 100, 320, 180);
    one.start_frame = 50;
    one.frames = Some(1);
    let one = render_scene(one).await.unwrap();
    assert_eq!(frames_of(&one.out_file), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn i8_concurrent_renders_of_the_same_key_share_one_render_and_both_succeed() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    let progress_a = Arc::new(AtomicUsize::new(0));
    let progress_b = Arc::new(AtomicUsize::new(0));
    let mk = |count: Arc<AtomicUsize>| {
        let mut r = base(
            proj,
            "scenes/counter.tsx",
            json!({"concurrent": 1}),
            6,
            320,
            180,
        );
        r.on_progress = Some(Box::new(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
        }));
        r
    };
    let (a, b) = tokio::join!(
        render_scene(mk(progress_a.clone())),
        render_scene(mk(progress_b.clone()))
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.out_file, b.out_file);
    let mut cached = [a.cached, b.cached];
    cached.sort();
    assert_eq!(cached, [false, true]);
    // One render's worth of frames.
    assert_eq!(
        progress_a.load(Ordering::SeqCst) + progress_b.load(Ordering::SeqCst),
        6
    );
    assert_eq!(frames_of(&a.out_file), 6);
    let parts: Vec<_> = cache_files(proj)
        .into_iter()
        .filter(|f| f.contains(".part-"))
        .collect();
    assert!(parts.is_empty(), "{parts:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_opaque_render_has_no_alpha_and_its_own_cache_key() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    let alpha = render_scene(base(proj, "scenes/counter.tsx", json!({}), 1, 320, 180))
        .await
        .unwrap();
    let mut r = base(proj, "scenes/counter.tsx", json!({}), 1, 320, 180);
    r.alpha = false;
    let opaque = render_scene(r).await.unwrap();
    assert!(!opaque.cached);
    assert_ne!(alpha.out_file, opaque.out_file);
    assert!(
        !pix_fmt(&opaque.out_file).contains('a'),
        "{}",
        pix_fmt(&opaque.out_file)
    );
    let px = rgba_frame0(&opaque.out_file, 320, 180);
    assert_eq!(px[3], 255);
}

// ---------------------------------------------------------------------------------------------------------------
// renderScene.test.ts › renderScene sandbox (I4), plus dynamic import() escapes (Task 9 review)
// ---------------------------------------------------------------------------------------------------------------

/// A loopback HTTP listener that counts every connection: a scene must never reach it.
fn counting_server() -> (u16, Arc<AtomicUsize>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            h.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let _ = s.write_all(
                b"HTTP/1.1 200 OK\r\naccess-control-allow-origin: *\r\ncontent-type: text/plain\r\ncontent-length: 8\r\n\r\nEXTERNAL",
            );
        }
    });
    (port, hits)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scene_can_read_project_files_but_not_files_outside_the_project_or_the_network() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = TempDir::new("proj");
    let proj = t.path();
    let root = t.outer();
    std::fs::write(root.join("secret.txt"), "SECRET").unwrap();
    std::fs::write(root.join("outside.js"), "export default 'OUTSIDE'\n").unwrap();
    t.write("media/ok.txt", "PROJECT");
    t.write("scenes/inside.js", "export default 'INSIDE'\n");
    let (port, hits) = counting_server();
    let secret_url = format!(
        "file:///{}",
        root.join("secret.txt")
            .to_string_lossy()
            .replace('\\', "/")
            .trim_start_matches('/')
    );
    // Boxes: white when the access succeeded with the expected body, else nothing. Box 5 is the positive control for
    // dynamic import (a project file); 6 and 7 are dynamic imports the bundler cannot see (`import(expr)`).
    let src = format!(
        r#"import {{ asset, useHold }} from '@ovs/scene'
import {{ useEffect, useState }} from 'react'
const get = (u: string, want: string) => fetch(u).then((r) => r.text()).then((t) => t === want, () => false)
const imp = (u: string, want: string) => import(/* runtime */ [u][0]).then((m) => m.default === want, () => false)
export default function Scene() {{
  const [r, setR] = useState<boolean[] | null>(null)
  const release = useHold('fetches')
  useEffect(() => {{
    Promise.all([
      get(asset('media/ok.txt'), 'PROJECT'),
      get({secret}, 'SECRET'),
      get('http://ovs-scene.invalid/..%2Fsecret.txt', 'SECRET'),
      get({external}, 'EXTERNAL'),
      new Promise<boolean>((res) => {{ try {{ const ws = new WebSocket({ws}); ws.onopen = () => res(true); ws.onerror = () => res(false) }} catch {{ res(false) }} }}),
      imp(asset('scenes/inside.js'), 'INSIDE'),
      imp(['https://example.com', 'x.js'].join('/'), 'EXTERNAL'),
      imp(['', '..', '..', 'outside.js'].join('/'), 'OUTSIDE'),
    ]).then((x) => {{ setR(x); release() }})
  }}, [])
  return <>{{(r ?? []).map((ok, i) => ok ? <div key={{i}} style={{{{ position: 'absolute', left: i * 20, top: 0, width: 10, height: 10, background: '#fff' }}}} /> : null)}}</>
}}
"#,
        secret = serde_json::to_string(&secret_url).unwrap(),
        external = serde_json::to_string(&format!("http://127.0.0.1:{port}/x")).unwrap(),
        ws = serde_json::to_string(&format!("ws://127.0.0.1:{port}/ws")).unwrap(),
    );
    t.write("scenes/probe.tsx", &src);
    let r = render_scene(SceneRenderReq::new(
        proj,
        "scenes/probe.tsx",
        30.0,
        160,
        20,
        1,
    ))
    .await
    .unwrap();
    let px = rgba_frame0(&r.out_file, 160, 20);
    let bx = |i: usize| px[(5 * 160 + i * 20 + 5) * 4 + 3];
    assert!(bx(0) > 200, "project file readable");
    assert_eq!(bx(1), 0, "file:// outside the project");
    assert_eq!(bx(2), 0, "traversal outside the project");
    assert_eq!(bx(3), 0, "http to another host");
    assert_eq!(bx(4), 0, "websocket to another host");
    assert!(bx(5) > 200, "dynamic import of a project file (control)");
    assert_eq!(bx(6), 0, "dynamic import from https://example.com");
    assert_eq!(bx(7), 0, "dynamic import of /../../outside.js");
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

#[test]
fn project_file_for_maps_only_files_inside_the_project() {
    let t = TempDir::new("내 영상 프로젝트");
    let proj = t.path();
    t.write("media/a b.txt", "x");
    t.write("media/한글.txt", "x");
    std::fs::write(t.outer().join("secret.txt"), "SECRET").unwrap();
    let base = "http://ovs-scene.invalid/";
    let real = |rel: &str| std::fs::canonicalize(proj.join(rel)).unwrap();
    let same = |a: Option<PathBuf>, b: PathBuf| {
        let a = a.expect("expected a project file");
        assert_eq!(std::fs::canonicalize(a).unwrap(), b);
    };
    same(
        project_file_for(proj, &format!("{base}media/a%20b.txt")),
        real("media/a b.txt"),
    );
    same(
        project_file_for(proj, &format!("{base}media/%ED%95%9C%EA%B8%80.txt?v=1#x")),
        real("media/한글.txt"),
    );
    for bad in [
        format!("{base}..%2Fsecret.txt"),
        format!("{base}..%5Csecret.txt"),
        format!("{base}media/..%2F..%2Fsecret.txt"),
        format!("{base}%2E%2E/secret.txt"),
        base.to_string(),
        format!("{base}media/nope.txt"),
        format!("{base}media/a%00b.txt"),
        format!("{base}media/%ZZ"),
        "http://other.invalid/media/a%20b.txt".to_string(),
        "http://ovs-scene.invalid:8080/media/a%20b.txt".to_string(),
        "https://ovs-scene.invalid/media/a%20b.txt".to_string(),
        format!(
            "file:///{}",
            proj.join("media/a b.txt")
                .to_string_lossy()
                .replace('\\', "/")
        ),
    ] {
        assert_eq!(project_file_for(proj, &bad), None, "{bad}");
    }
    if cfg!(windows) {
        assert_eq!(
            project_file_for(proj, &format!("{base}C:%5CWindows%5Cwin.ini")),
            None
        );
    }
    // The page URL is not a project file.
    assert_eq!(project_file_for(proj, SCENE_PAGE_URL), None);
}

/// A link inside the project that points outside it is refused (real path check, as `bundle.rs` does).
#[test]
fn project_file_for_refuses_a_link_that_escapes_the_project() {
    let t = TempDir::new("proj");
    let proj = t.path();
    let outside = t.outer().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "SECRET").unwrap();
    #[cfg(windows)]
    {
        // A junction needs no admin rights.
        let st = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(proj.join("link"))
            .arg(&outside)
            .output()
            .unwrap();
        assert!(
            st.status.success(),
            "{}",
            String::from_utf8_lossy(&st.stderr)
        );
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, proj.join("link")).unwrap();
    assert!(proj.join("link/secret.txt").is_file());
    assert_eq!(
        project_file_for(proj, "http://ovs-scene.invalid/link/secret.txt"),
        None
    );
}

// ---------------------------------------------------------------------------------------------------------------
// Chrome lookup (Global Constraints order) and Review Focus 5
// ---------------------------------------------------------------------------------------------------------------

fn shell_exe() -> &'static str {
    if cfg!(windows) {
        "chrome-headless-shell.exe"
    } else {
        "chrome-headless-shell"
    }
}

#[test]
fn resolve_chrome_prefers_ovs_chrome_when_it_exists() {
    let everything = |_: &Path| true;
    let got = resolve_chrome(
        Some("/opt/my chrome/chrome"),
        Some(Path::new("/app")),
        &[PathBuf::from("/repo/crates/x")],
        &everything,
    )
    .unwrap();
    assert_eq!(got, PathBuf::from("/opt/my chrome/chrome"));
}

#[test]
fn resolve_chrome_ovs_chrome_set_but_missing_is_missing_tool_without_fallback() {
    let only_bundled = |p: &Path| p.ends_with(shell_exe());
    let err = resolve_chrome(
        Some("C:/definitely/not/here/chrome.exe"),
        Some(Path::new("/app")),
        &[],
        &only_bundled,
    )
    .unwrap_err();
    match &err {
        RenderError::MissingTool { tool, .. } => assert_eq!(tool, "chrome"),
        other => panic!("expected MissingTool, got {other:?}"),
    }
    assert_eq!(err.code(), "MissingTool");
    assert!(err.to_string().starts_with("chrome not found"), "{err}");
    assert!(err.to_string().contains("OVS_CHROME"), "{err}");
}

#[test]
fn resolve_chrome_uses_the_shell_next_to_the_executable_before_the_dev_cache() {
    let Some(plat) = chrome_platform() else {
        return;
    };
    let exe_dir = PathBuf::from("/app/bin");
    let shipped = exe_dir
        .join("chrome-headless-shell")
        .join(plat)
        .join(shell_exe());
    let cache = PathBuf::from("/repo/.cache/chrome-headless-shell")
        .join(plat)
        .join(shell_exe());
    let exists = |p: &Path| p == shipped || p == cache;
    for env in [None, Some("")] {
        let got = resolve_chrome(
            env,
            Some(&exe_dir),
            &[PathBuf::from("/repo/target/debug")],
            &exists,
        )
        .unwrap();
        assert_eq!(got, shipped);
    }
}

#[test]
fn resolve_chrome_finds_the_dev_cache_in_the_workspace_root() {
    let Some(plat) = chrome_platform() else {
        return;
    };
    let cache = PathBuf::from("/repo/.cache/chrome-headless-shell")
        .join(plat)
        .join(shell_exe());
    let system = system_chrome_paths()[0].clone();
    let exists = |p: &Path| p == cache || p == system;
    let got = resolve_chrome(
        None,
        Some(Path::new("/repo/target/debug/deps")),
        &[
            PathBuf::from("/repo/target/debug/deps"),
            PathBuf::from("/repo"),
        ],
        &exists,
    )
    .unwrap();
    assert_eq!(got, cache);
    // A folder below the root is not walked up from: without the root, the system Chrome is next.
    let got = resolve_chrome(
        None,
        None,
        &[PathBuf::from("/repo/target/debug/deps")],
        &exists,
    )
    .unwrap();
    assert_eq!(got, system);
}

/// The dev cache is looked up in the workspace root itself, never in the folders above it (`C:\.cache`, …).
#[test]
fn resolve_chrome_never_looks_above_the_workspace_root() {
    let Some(plat) = chrome_platform() else {
        return;
    };
    let decoy = PathBuf::from("/up/.cache/chrome-headless-shell")
        .join(plat)
        .join(shell_exe());
    let exists = |p: &Path| p == decoy;
    let err = resolve_chrome(None, None, &[PathBuf::from("/up/workspace")], &exists).unwrap_err();
    assert_eq!(err.code(), "MissingTool");
}

#[test]
fn resolve_chrome_falls_back_to_the_system_chrome_then_errors() {
    let system = system_chrome_paths();
    assert!(!system.is_empty());
    if cfg!(windows) {
        assert_eq!(
            system[0],
            PathBuf::from("C:/Program Files/Google/Chrome/Application/chrome.exe")
        );
    }
    let last = system.last().unwrap().clone();
    let exists = |p: &Path| p == last;
    let got = resolve_chrome(
        None,
        Some(Path::new("/app")),
        &[PathBuf::from("/repo")],
        &exists,
    )
    .unwrap();
    assert_eq!(got, last);

    let nothing = |_: &Path| false;
    let err = resolve_chrome(
        None,
        Some(Path::new("/app")),
        &[PathBuf::from("/repo")],
        &nothing,
    )
    .unwrap_err();
    assert!(
        matches!(&err, RenderError::MissingTool { tool, .. } if tool == "chrome"),
        "{err:?}"
    );
    assert!(err.to_string().contains("pnpm fetch:chrome"), "{err}");
}

/// Review Focus 5 end to end: the real process env `OVS_CHROME` names a missing file → `MissingTool { tool: "chrome" }`
/// from `render_scene`, promptly (no hang, no panic). The env is set only in a child copy of this test binary.
#[test]
fn ovs_chrome_pointing_at_a_missing_file_fails_render_scene_with_missing_tool() {
    const CHILD: &str = "OVS_T10_MISSING_CHROME_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let t = render_project();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let err = rt
            .block_on(async {
                tokio::time::timeout(
                    Duration::from_secs(30),
                    render_scene(base(t.path(), "scenes/plain.html", json!({}), 2, 64, 36)),
                )
                .await
            })
            .expect("render_scene hung")
            .unwrap_err();
        match &err {
            RenderError::MissingTool { tool, .. } => assert_eq!(tool, "chrome"),
            other => panic!("expected MissingTool, got {other:?}"),
        }
        assert!(
            !t.path().join("cache/scenes").read_dir().is_ok_and(|mut d| d
                .any(|e| e.is_ok_and(|e| e.file_name().to_string_lossy().contains("part"))))
        );
        return;
    }
    let t0 = Instant::now();
    // The test's full name in this binary: its module path without the crate's root (`all::`).
    let name = format!(
        "{}::ovs_chrome_pointing_at_a_missing_file_fails_render_scene_with_missing_tool",
        module_path!().split_once("::").map_or("", |(_, m)| m)
    );
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            name.trim_start_matches("::"),
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, "1")
        .env("OVS_CHROME", "C:/definitely/not/here/chrome.exe")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("1 passed"));
    assert!(t0.elapsed() < Duration::from_secs(60));
}

#[test]
fn stable_stringify_matches_the_ts_cache_key_encoding() {
    assert_eq!(stable_stringify(&json!({})), "{}");
    assert_eq!(
        stable_stringify(
            &json!({"b": 2, "a": [1, 1.5, "x\n\"y\"", null, true], "c": {"z": {}, "y": -0.0}})
        ),
        r#"{"a":[1,1.5,"x\n\"y\"",null,true],"b":2,"c":{"y":0,"z":{}}}"#
    );
    assert_eq!(stable_stringify(&json!(1e21)), "1e+21");
    assert_eq!(stable_stringify(&json!("한글")), "\"한글\"");
}

/// Every frame as raw RGBA, in order.
fn rgba_all(file: &Path) -> Vec<u8> {
    Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(file)
        .args(["-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"])
        .output()
        .unwrap()
        .stdout
}

/// Speed without a cost: several pages take frames in turns and the screenshots use Chrome's fast PNG encoding, and
/// the result is the same, pixel for pixel and frame by frame (the counter draws its frame number, so an out-of-order
/// frame shows), as one page with the default encoding.
#[tokio::test(flavor = "multi_thread")]
async fn several_pages_and_fast_capture_give_the_same_frames_in_order() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    let mut one = base(proj, "scenes/counter.tsx", json!({}), 10, 640, 360);
    one.pages = Some(1);
    one.fast_capture = false;
    let one = render_scene(one).await.unwrap();
    // Other props (the same pixels): not the first render's cache file.
    let mut many = base(
        proj,
        "scenes/counter.tsx",
        json!({ "label": "f" }),
        10,
        640,
        360,
    );
    many.pages = Some(4);
    many.fast_capture = true;
    let many = render_scene(many).await.unwrap();
    assert!(!many.cached);
    assert_eq!(frames_of(&many.out_file), 10);
    let (a, b) = (rgba_all(&one.out_file), rgba_all(&many.out_file));
    assert_eq!(a.len(), 640 * 360 * 4 * 10);
    assert!(a == b, "the frames differ");
}

/// How fast a 1080p title scene renders with 1, 2, 4 and 6 pages (run by hand:
/// `cargo test -p ovs-render --test render_scene bench_ -- --ignored --nocapture`).
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn bench_title_scene_1080p() {
    prerequisites();
    let t = render_project();
    let title =
        std::fs::read_to_string(repo_root().join("playbooks/guide/scenes-react.md")).unwrap();
    let start = title.find("<!-- example:title-card.tsx -->").unwrap();
    let body = &title[start..];
    let a = body.find("```tsx").unwrap() + 6;
    let b = body[a..].find("```").unwrap() + a;
    t.write("scenes/title.tsx", &body[a..b]);
    for (pages, fast) in [(1, false), (4, true), (6, true), (8, true)] {
        let mut r = base(
            t.path(),
            "scenes/title.tsx",
            json!({ "run": format!("{pages}-{fast}") }),
            150,
            1920,
            1080,
        );
        r.pages = Some(pages);
        r.fast_capture = fast;
        let t0 = Instant::now();
        render_scene(r).await.unwrap();
        let s = t0.elapsed().as_secs_f64();
        eprintln!(
            "pages {pages} fast {fast}: 150 frames in {s:.1}s = {:.1} fps",
            150.0 / s
        );
    }
}

/// How much memory Chrome holds while a scene renders with 1, 3 and 6 pages, at 1080p and 4K (run by hand:
/// `cargo test -p ovs-render --test render_scene measure_ -- --ignored --nocapture`). Peak working set of every
/// chrome-headless-shell process, sampled every 50 ms.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn measure_page_memory() {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    prerequisites();
    let t = render_project();
    let title =
        std::fs::read_to_string(repo_root().join("playbooks/guide/scenes-react.md")).unwrap();
    let start = title.find("<!-- example:title-card.tsx -->").unwrap();
    let body = &title[start..];
    let a = body.find("```tsx").unwrap() + 6;
    let b = body[a..].find("```").unwrap() + a;
    t.write("scenes/title.tsx", &body[a..b]);
    for (w, h) in [(1920u32, 1080u32), (3840, 2160)] {
        for pages in [1u32, 3, 6] {
            let peak = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (pk, st) = (peak.clone(), stop.clone());
            let sampler = std::thread::spawn(move || {
                let mut sys = System::new().expect("sysinfo");
                while !st.load(Ordering::SeqCst) {
                    sys.refresh_processes_specifics(
                        ProcessesToUpdate::All,
                        true,
                        ProcessRefreshKind::nothing().with_memory(),
                    );
                    let total: u64 = sys
                        .processes()
                        .values()
                        .filter(|p| {
                            p.name()
                                .to_string_lossy()
                                .starts_with("chrome-headless-shell")
                        })
                        .map(|p| p.memory())
                        .sum();
                    pk.fetch_max(total, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(50));
                }
            });
            let mut r = base(
                t.path(),
                "scenes/title.tsx",
                json!({ "m": format!("{w}-{pages}") }),
                90,
                w,
                h,
            );
            r.pages = Some(pages);
            let t0 = Instant::now();
            render_scene(r).await.unwrap();
            let s = t0.elapsed().as_secs_f64();
            stop.store(true, Ordering::SeqCst);
            sampler.join().unwrap();
            eprintln!(
                "{w}x{h} pages {pages}: chrome peak {:.0} MB, {:.1} fps",
                peak.load(Ordering::SeqCst) as f64 / 1_048_576.0,
                90.0 / s
            );
        }
    }
}

/// How many pages a PC gets: the fewest of what its cores, its free memory, the output size and the frame count allow
/// (measured: a page holds ~90 MB at 1080p, ~105 MB at 4K; 4K gains nothing past 3 pages).
#[test]
fn the_page_count_follows_the_pcs_cores_free_memory_and_the_output_size() {
    use ovs_render::scene::scene_pages_for;
    const GB: u64 = 1_073_741_824;
    const MB: u64 = 1_048_576;
    // This PC: 16 threads, plenty free, 1080p: 6 (more gained nothing).
    assert_eq!(scene_pages_for(16, Some(20 * GB), 1920, 1080, 150), 6);
    // A 4-thread laptop: 2.
    assert_eq!(scene_pages_for(4, Some(4 * GB), 1920, 1080, 150), 2);
    // Many cores but little free memory: memory decides (half of 800 MB free, ~180 MB a 1080p page).
    assert_eq!(scene_pages_for(16, Some(800 * MB), 1920, 1080, 150), 2);
    // Almost nothing free: still one page, never zero.
    assert_eq!(scene_pages_for(16, Some(100 * MB), 1920, 1080, 150), 1);
    // 4K: no more than 3, and a 4K page needs twice the memory.
    assert_eq!(scene_pages_for(16, Some(20 * GB), 3840, 2160, 150), 3);
    assert_eq!(scene_pages_for(16, Some(1500 * MB), 3840, 2160, 150), 2);
    // A small output: up to 6.
    assert_eq!(scene_pages_for(16, Some(20 * GB), 1280, 720, 150), 6);
    // Two threads: one page.
    assert_eq!(scene_pages_for(2, Some(8 * GB), 1920, 1080, 150), 1);
    // Memory unknown (it could not be read): at most 2.
    assert_eq!(scene_pages_for(16, None, 1920, 1080, 150), 2);
    // Never more pages than frames.
    assert_eq!(scene_pages_for(16, Some(20 * GB), 1920, 1080, 3), 3);
}

// ---------------------------------------------------------------------------------------------------------------
// Motion graphics 2: HTML scenes that seek by themselves
// ---------------------------------------------------------------------------------------------------------------

/// Spec goal 1: an ordinary web page with no `window.__ovs` of its own. Three 20 px columns go from black to white in
/// one second: CSS keyframes, a requestAnimationFrame loop, and the Web Animations API.
const AUTO: &str = r##"<!doctype html>
<html><head><style>
  body { margin: 0; background: #000 }
  div { position: absolute; top: 0; width: 20px; height: 30px; background: #000 }
  #css { left: 0; animation: g 1s linear forwards }
  @keyframes g { from { background: rgb(0, 0, 0) } to { background: rgb(255, 255, 255) } }
</style></head><body>
<div id="css"></div><div id="raf" style="left:20px"></div><div id="waapi" style="left:40px"></div>
<script>
  const raf = document.getElementById('raf')
  function loop(ts) {
    const v = Math.min(255, Math.round(ts * 0.255))
    raf.style.background = `rgb(${v}, ${v}, ${v})`
    requestAnimationFrame(loop)
  }
  requestAnimationFrame(loop)
  document.getElementById('waapi').animate(
    [{ background: 'rgb(0, 0, 0)' }, { background: 'rgb(255, 255, 255)' }],
    { duration: 1000, fill: 'forwards' },
  )
</script></body></html>"##;

/// Every column shows the right grey at every frame, and 4 pages give the same frames as 1 (Review Focus 1).
#[tokio::test(flavor = "multi_thread")]
async fn an_html_scene_seeks_css_raf_and_web_animations_by_itself() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    t.write("scenes/auto.html", AUTO);
    let mut outs = Vec::new();
    for pages in [1u32, 4] {
        let mut r = base(
            proj,
            "scenes/auto.html",
            json!({ "pages": pages }),
            11,
            60,
            30,
        );
        r.fps = 10.0;
        r.alpha = false;
        r.pages = Some(pages);
        let out = render_scene(r).await.unwrap();
        let px = rgba_all(&out.out_file);
        assert_eq!(px.len(), 60 * 30 * 4 * 11);
        for f in 0..11usize {
            let want = (25.5 * f as f64).round() as i32;
            for (name, x) in [("css", 10usize), ("raf", 30), ("waapi", 50)] {
                let got = px[(f * 60 * 30 + 15 * 60 + x) * 4] as i32;
                assert!(
                    (got - want).abs() <= 3,
                    "{pages} pages, {name} at frame {f}: {got}, want {want}"
                );
            }
        }
        outs.push(px);
    }
    assert!(outs[0] == outs[1], "1 page and 4 pages differ");
}

/// A white square fades in over 0.2 s with the Web Animations API, started as the page loads. When it finishes it
/// writes its last frame into the style and goes away, as Motion's `animate()` does.
const EARLY_WAAPI: &str = r##"<!doctype html>
<html><head><style>
  body { margin: 0; background: #000 }
  #a { position: absolute; left: 0; top: 0; width: 20px; height: 20px; background: #fff; opacity: 0 }
</style></head><body>
<div id="a"></div>
<script>
  const el = document.getElementById('a')
  const a = el.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 200, fill: 'forwards' })
  a.onfinish = () => { el.style.opacity = '1'; a.cancel() }
</script></body></html>"##;

/// A page that waits for others to open before its first frame (8 pages open one after another) must not let a Web
/// Animation run on the real clock in the meantime: it finished there and took itself away, so that page drew the end
/// state from frame 0 (the motion-waapi example differed between 1 and 3 pages under load).
#[tokio::test(flavor = "multi_thread")]
async fn a_web_animation_started_while_the_page_loads_is_on_scene_time_from_the_start() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    t.write("scenes/early.html", EARLY_WAAPI);
    for pages in [1u32, 8] {
        let mut r = base(
            proj,
            "scenes/early.html",
            json!({ "pages": pages }),
            8,
            40,
            20,
        );
        r.fps = 20.0;
        r.alpha = false;
        r.pages = Some(pages);
        let px = rgba_all(&render_scene(r).await.unwrap().out_file);
        assert_eq!(px.len(), 40 * 20 * 4 * 8);
        for f in 0..8usize {
            let want = (255.0 * (f as f64 * 50.0 / 200.0).min(1.0)).round() as i32;
            let got = px[(f * 40 * 20 + 10 * 40 + 10) * 4] as i32;
            assert!(
                (got - want).abs() <= 3,
                "{pages} pages, frame {f}: {got}, want {want}"
            );
        }
    }
}

/// A square brightens with a CSS animation while it has the class `go`; the scene takes the class away at frame 5.
const CLASS_OFF: &str = r##"<!doctype html>
<html><head><style>
  body { margin: 0; background: #000 }
  #a { position: absolute; left: 0; top: 0; width: 20px; height: 20px; background: rgb(0, 0, 0) }
  #a.go { animation: g 1s linear forwards }
  @keyframes g { from { background: rgb(0, 0, 0) } to { background: rgb(255, 255, 255) } }
</style></head><body>
<div id="a" class="go"></div>
<script>
  ovs.onFrame((f) => document.getElementById('a').classList.toggle('go', f < 5))
</script></body></html>"##;

/// Taking the class away stops a CSS animation (Chrome cancels it): OVS must not bring it back at its scene time.
#[tokio::test(flavor = "multi_thread")]
async fn a_css_animation_stopped_by_removing_its_class_stays_stopped() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    t.write("scenes/class-off.html", CLASS_OFF);
    let mut r = base(proj, "scenes/class-off.html", json!({}), 8, 40, 20);
    r.fps = 10.0;
    r.alpha = false;
    r.pages = Some(1);
    let px = rgba_all(&render_scene(r).await.unwrap().out_file);
    assert_eq!(px.len(), 40 * 20 * 4 * 8);
    for f in 0..8usize {
        let want = if f < 5 {
            (25.5 * f as f64).round() as i32
        } else {
            0
        };
        let got = px[(f * 40 * 20 + 10 * 40 + 10) * 4] as i32;
        assert!((got - want).abs() <= 3, "frame {f}: {got}, want {want}");
    }
}

/// Review Focus 4: a folder scene (index.html + style.css + main.js) loads its files from its own folder.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_scene_loads_its_css_and_js_from_its_own_folder() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    t.write(
        "scenes/깃발 scene/index.html",
        "<!doctype html><html><head><link rel=\"stylesheet\" href=\"style.css\"></head>\
         <body><div id=\"a\"></div><script src=\"main.js\"></script></body></html>",
    );
    t.write(
        "scenes/깃발 scene/style.css",
        "body { margin: 0; background: #000 } #a { width: 20px; height: 20px; background: rgb(0, 255, 0) }",
    );
    t.write(
        "scenes/깃발 scene/main.js",
        "document.getElementById('a').style.marginLeft = '20px'",
    );
    let mut r = base(proj, "scenes/깃발 scene", json!({}), 2, 60, 30);
    r.alpha = false;
    let out = render_scene(r).await.unwrap();
    let px = rgba_frame0(&out.out_file, 60, 30);
    let at = |x: usize, y: usize| &px[(y * 60 + x) * 4..(y * 60 + x) * 4 + 3];
    assert!(
        at(30, 10)[1] > 200 && at(30, 10)[0] < 50,
        "{:?}",
        at(30, 10)
    );
    assert!(at(10, 10)[1] < 50, "{:?}", at(10, 10));
}

/// Goal 5: the internet is open, OVS and the local network are not, over https and wss too (the counting server sees
/// nothing); and a load that failed is named in the scene's error (Review Focus 2).
#[tokio::test(flavor = "multi_thread")]
async fn a_scene_cannot_reach_the_local_network_over_https_or_wss_and_failed_loads_are_named() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    let (port, hits) = counting_server();
    t.write(
        "scenes/net.html",
        &format!(
            r#"<!doctype html><html><head></head><body><script>
  const release = ovs.hold('net')
  const ws = (u) => new Promise((res) => {{ try {{ const s = new WebSocket(u); s.onopen = () => res(true); s.onerror = () => res(false) }} catch {{ res(false) }} }})
  Promise.all([
    fetch('https://127.0.0.1:{port}/x').then(() => true, () => false),
    fetch('https://localhost:{port}/x').then(() => true, () => false),
    fetch('http://127.0.0.1:{port}/x').then(() => true, () => false),
    ws('wss://127.0.0.1:{port}/ws'),
    ws('ws://localhost:{port}/ws'),
    ws('ws://127.0.0.1:{port}/ws'),
  ]).then((r) => {{ document.body.dataset.r = r.join(); release() }})
</script></body></html>"#
        ),
    );
    t.write(
        "scenes/lib.html",
        &format!(
            r#"<!doctype html><html><head><script src="https://127.0.0.1:{port}/lib.js"></script></head>
<body><script>window.lib.go()</script></body></html>"#
        ),
    );
    let ok = render_scene(base(proj, "scenes/net.html", json!({}), 1, 64, 36)).await;
    assert!(ok.is_ok(), "{ok:?}");
    let err = render_scene(base(proj, "scenes/lib.html", json!({}), 1, 64, 36))
        .await
        .unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains(&format!("https://127.0.0.1:{port}/lib.js")),
        "{msg}"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);
}

/// Goal 5, the open side: a scene loads from the internet through the proxy (needs the internet, so run by hand:
/// `cargo test -p ovs-render --test render_scene internet -- --ignored`).
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn a_scene_loads_from_the_internet() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    t.write(
        "scenes/web.html",
        r#"<!doctype html><html><head></head><body style="margin:0;background:#000"><script>
  const release = ovs.hold('web')
  const img = new Image()
  const done = (ok) => {
    document.body.style.background = ok ? 'rgb(0, 255, 0)' : 'rgb(255, 0, 0)'
    release()
  }
  img.onload = () => done(true)
  img.onerror = () => done(false)
  img.src = 'https://www.google.com/favicon.ico'
</script></body></html>"#,
    );
    let mut r = base(proj, "scenes/web.html", json!({}), 1, 16, 16);
    r.alpha = false;
    let out = render_scene(r).await.unwrap();
    let px = rgba_frame0(&out.out_file, 16, 16);
    assert!(px[1] > 200 && px[0] < 50, "{:?}", &px[..4]);
}

/// Goal 4: an HTML scene imports the checked libraries by their package names, with nothing installed.
#[tokio::test(flavor = "multi_thread")]
async fn an_html_scene_imports_the_checked_libraries_by_name() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    t.write(
        "scenes/libs.html",
        r#"<!doctype html><html><head></head><body style="margin:0;background:#000"><script type="module">
  import * as THREE from 'three'
  import { scaleLinear } from 'd3'
  import { animate } from 'motion'
  import lottie from 'lottie-web'
  import { utils } from 'animejs'
  const ok = THREE.REVISION && scaleLinear()(0.5) === 0.5 && typeof animate === 'function' && typeof lottie.loadAnimation === 'function' && utils
  document.body.style.background = ok ? 'rgb(0, 255, 0)' : 'rgb(255, 0, 0)'
</script></body></html>"#,
    );
    let mut r = base(proj, "scenes/libs.html", json!({}), 1, 16, 16);
    r.alpha = false;
    let out = render_scene(r).await.unwrap();
    let px = rgba_frame0(&out.out_file, 16, 16);
    assert!(px[1] > 200 && px[0] < 50, "{:?}", &px[..4]);
}

/// Review fix: a page without a head stays in standards mode (OVS's script never goes before the doctype).
#[tokio::test(flavor = "multi_thread")]
async fn a_scene_without_a_head_stays_in_standards_mode() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    t.write(
        "scenes/nohead.html",
        "<!doctype html><body style=\"margin:0\"><script>document.body.style.background = document.compatMode === 'CSS1Compat' ? 'rgb(0, 255, 0)' : 'rgb(255, 0, 0)'</script></body>",
    );
    let mut r = base(proj, "scenes/nohead.html", json!({}), 1, 16, 16);
    r.alpha = false;
    let px = rgba_frame0(&render_scene(r).await.unwrap().out_file, 16, 16);
    assert!(px[1] > 200 && px[0] < 50, "{:?}", &px[..4]);
}

/// Review fix (Review Focus 2): what the page's own markup asks for (an image, a stylesheet, a font, a script) and
/// cannot load fails the frame with a scene error naming it, instead of a frame drawn without it. A load the scene
/// makes from its script (fetch, new Image) stays the scene's to handle.
#[tokio::test(flavor = "multi_thread")]
async fn a_missing_resource_the_markup_asks_for_fails_the_frame_naming_it() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    t.write(
        "scenes/img.html",
        "<!doctype html><html><head></head><body><img src=\"https://127.0.0.1:1/missing-logo.png\"></body></html>",
    );
    let err = render_scene(base(proj, "scenes/img.html", json!({}), 1, 64, 36))
        .await
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("https://127.0.0.1:1/missing-logo.png"),
        "{err}"
    );
    t.write(
        "scenes/css.html",
        "<!doctype html><html><head><link rel=\"stylesheet\" href=\"https://localhost:1/theme.css\"></head><body>x</body></html>",
    );
    let err = render_scene(base(proj, "scenes/css.html", json!({}), 1, 64, 36))
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("https://localhost:1/theme.css"),
        "{err}"
    );
    // What the scene's own script fetches is its own to handle, also while the page opens.
    t.write(
        "scenes/own.html",
        "<!doctype html><html><head><script>fetch('https://localhost:1/own.json').catch(() => {})</script></head><body>x</body></html>",
    );
    render_scene(base(proj, "scenes/own.html", json!({}), 1, 64, 36))
        .await
        .unwrap();
}

/// A project file is named by its place in the project, as it is written there: not by the address the page has for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_missing_file_the_markup_asks_for_is_named_by_its_place_in_the_project() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    for (scene, tag, name) in [
        (
            "tag",
            "<script src='./없는 파일.js'></script>",
            "scenes/없는 파일.js",
        ),
        (
            "style",
            "<link rel='stylesheet' href='../모양/없는 모양.css?v=2'>",
            "모양/없는 모양.css",
        ),
        (
            "percent",
            "<script src='100% 없는.js'></script>",
            "scenes/100% 없는.js",
        ),
    ] {
        let file = format!("scenes/{scene}.html");
        t.write(
            &file,
            &format!("<!doctype html><html><head>{tag}</head><body>x</body></html>"),
        );
        let made = render_scene(base(proj, &file, json!({}), 1, 64, 36)).await;
        let err = made.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(
            err.ends_with(&format!("asks for: {name}")),
            "{scene}: {err}"
        );
    }
}

/// A picture, a video or a font of the project that is not there: the frame it is missing from fails, naming it, instead
/// of being drawn without it. What the scene deals with itself stays the scene's.
#[tokio::test(flavor = "multi_thread")]
async fn a_missing_picture_video_or_font_of_the_project_fails_the_frame_naming_it() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    let page = |head: &str, body: &str| {
        format!("<!doctype html><html><head>{head}</head><body>{body}</body></html>")
    };
    for (scene, head, body, name) in [
        (
            "img",
            "",
            "<img src='../media/없는 그림.png'>",
            "media/없는 그림.png",
        ),
        (
            "srcset",
            "",
            "<img srcset='no.png 1x, no2.png 2x'>",
            "scenes/no",
        ),
        (
            "svg",
            "",
            "<svg width='9' height='9'><image href='no.png' width='9' height='9'/></svg>",
            "scenes/no.png",
        ),
        (
            "video",
            "",
            "<video src='../media/no.mp4' muted></video>",
            "media/no.mp4",
        ),
        (
            "source",
            "",
            "<video muted><source src='../media/no.webm'></video>",
            "media/no.webm",
        ),
        (
            "poster",
            "",
            "<video poster='no.jpg'></video>",
            "scenes/no.jpg",
        ),
        (
            "css",
            "<style>body { background: url(no.png) }</style>",
            "x",
            "scenes/no.png",
        ),
        (
            "made",
            "",
            "<script>document.body.append(Object.assign(document.createElement('video'), { src: ovs.asset('media/no.mp4') }))</script>",
            "media/no.mp4",
        ),
        (
            "shadow",
            "",
            "<div id='h'></div><script>h.attachShadow({ mode: 'open' }).innerHTML = '<img src=\"no.png\">'</script>",
            "scenes/no.png",
        ),
        (
            "font",
            "<style>@font-face { font-family: Own; src: url(no.woff2) } body { font-family: Own }</style>",
            "x",
            "scenes/no.woff2",
        ),
    ] {
        let file = format!("scenes/{scene}.html");
        t.write(&file, &page(head, body));
        let made = render_scene(base(proj, &file, json!({}), 1, 64, 36)).await;
        let err = made.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(
            err.contains(&format!("asks for: {name}")),
            "{scene}: {err:?}"
        );
    }
    t.write(
        "scenes/part.tsx",
        "import { Img, asset } from '@ovs/scene'\nexport default () => <Img src={asset('media/없는 그림.png')} />",
    );
    let made = render_scene(base(proj, "scenes/part.tsx", json!({}), 1, 64, 36)).await;
    let err = made.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err.contains("asks for: media/없는 그림.png"), "{err:?}");
    // One that comes later fails the frame it comes on.
    t.write(
        "scenes/later.html",
        &page(
            "",
            "<img id='i'><script>ovs.onFrame((f) => { if (f === 3) i.src = 'no.png' })</script>",
        ),
    );
    let made = render_scene(base(proj, "scenes/later.html", json!({}), 6, 64, 36)).await;
    match made.unwrap_err() {
        RenderError::Scene { frame, message } => {
            assert!(
                frame >= 3 && message.ends_with("scenes/no.png"),
                "{frame}: {message}"
            )
        }
        e => panic!("{e}"),
    }

    t.write(
        "media/there.svg",
        "<svg xmlns='http://www.w3.org/2000/svg' width='4' height='4'/>",
    );
    for (scene, body) in [
        (
            "fetched",
            "<script type='module'>const r = await fetch('no.png'); document.title = r.status</script>",
        ),
        (
            "loaded",
            "<script>const i = new Image(); i.onerror = () => { document.title = 'none' }; i.src = 'no.png'</script>",
        ),
        (
            "other",
            "<img src='no.png' onerror=\"this.onerror = null; this.src = '../media/there.svg'\">",
        ),
        ("away", "<img src='no.png' onerror='this.remove()'>"),
        (
            "hidden",
            "<img src='no.png' onerror=\"this.style.display = 'none'\">",
        ),
        (
            "next",
            "<video muted><source src='no.webm' onerror='this.parentNode.remove()'></video>",
        ),
    ] {
        let file = format!("scenes/{scene}.html");
        t.write(&file, &page("", body));
        let made = render_scene(base(proj, &file, json!({}), 1, 64, 36)).await;
        assert!(made.is_ok(), "{scene}: {}", made.unwrap_err());
    }
    // What an OVS drew that did not ask yet is drawn again, once.
    let away = || render_scene(base(proj, "scenes/away.html", json!({}), 1, 64, 36));
    let out = away().await.unwrap();
    assert!(out.cached);
    let note = out.out_file.with_extension("json");
    let mut old: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&note).unwrap()).unwrap();
    old.as_object_mut().unwrap().remove("absentAsked");
    std::fs::write(&note, old.to_string()).unwrap();
    assert!(!away().await.unwrap().cached);
    assert!(away().await.unwrap().cached);

    // Also behind more loads than a page keeps a list of by itself (250).
    let many: String = (0..260)
        .map(|i| format!("<i style='background: url(../media/there.svg?{i})'>.</i>"))
        .collect();
    t.write(
        "scenes/many.html",
        &page("", &format!("{many}<script>onload = () => {{ document.body.style.background = 'url(no.png)' }}</script>")),
    );
    let made = render_scene(base(proj, "scenes/many.html", json!({}), 2, 64, 36)).await;
    let err = made.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err.contains("scenes/no.png"), "{err:?}");
}

/// A file of the project that is not there: a script tag's, and one a module imports, whose module then never runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_missing_script_or_import_of_the_project_fails_the_frame_naming_it() {
    prerequisites();
    let _slot = CHROMES.acquire().await.unwrap();
    let t = render_project();
    let proj = t.path();
    for (scene, body) in [
        ("tag", "<script src='./gone.js'></script>"),
        (
            "import",
            "<script type='module'>import './gone.js'; document.body.style.background = 'red'</script>",
        ),
        ("deeper", "<script type='module' src='./part.js'></script>"),
    ] {
        t.write(
            "scenes/part.js",
            "import { x } from './gone.js'; document.title = x",
        );
        let file = format!("scenes/{scene}.html");
        t.write(
            &file,
            &format!("<!doctype html><html><head></head><body>{body}</body></html>"),
        );
        let made = render_scene(base(proj, &file, json!({}), 1, 64, 36)).await;
        let err = made.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(err.contains("gone.js"), "{scene}: {err}");
    }
    // A name is said as it is written, not as an address spells it.
    t.write(
        "scenes/korean.html",
        "<!doctype html><html><head></head><body><script type='module'>import './없는 파일.js'</script></body></html>",
    );
    let made = render_scene(base(proj, "scenes/korean.html", json!({}), 1, 64, 36)).await;
    let err = made.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err.contains("없는 파일.js"), "{err}");
    // So is one with a percent sign of its own, which an address may hold bare.
    t.write(
        "scenes/percent.html",
        "<!doctype html><html><head></head><body><script type='module'>import './100% 없는 파일.js'</script></body></html>",
    );
    let made = render_scene(base(proj, "scenes/percent.html", json!({}), 1, 64, 36)).await;
    let err = made.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err.contains("100% 없는 파일.js"), "{err}");
    // One the page loads by itself and does without stays the page's to handle.
    t.write(
        "scenes/own.html",
        "<!doctype html><html><head></head><body><script type='module'>try { await import('./gone.js') } catch {}</script></body></html>",
    );
    render_scene(base(proj, "scenes/own.html", json!({}), 1, 64, 36))
        .await
        .unwrap();
}
