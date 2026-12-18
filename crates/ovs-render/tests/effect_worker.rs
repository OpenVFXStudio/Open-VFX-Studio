//! Stage 3 Task 7: effect pages render in headless Chrome over the pump's raw-pixel socket (ovs-dev
//! `docs/superpowers/plans/2026-12-18-effect-pages.md`). Real Chrome (the dev cache's chrome-headless-shell), WebGL on
//! SwiftShader so results are the same on every PC; `OVS_SCENE_GPU=1` puts `identity_chain_is_exact` on the GPU.
//! Needs the built scene package (`pnpm --filter @ovs/scene build`: `effect-host.js`, `effect-runtime.js`).
use futures::{SinkExt, StreamExt};
use ovs_project::effect_page::parse_effect_header;
use ovs_render::effects::{EffectChain, EffectWorker, FrameMeta, Transport};
use ovs_render::scene::{HOLD_TIMEOUT_MS, RenderError, SceneBrowser};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

/// Each test launches its own Chrome; cap how many run at once so the timing assertions stay meaningful.
static CHROMES: Semaphore = Semaphore::const_new(3);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

/// The prerequisites, checked loudly (never a silent skip).
fn prerequisites() {
    for f in ["effect-host.js", "effect-runtime.js"] {
        let p = repo_root().join("packages/scene/dist").join(f);
        assert!(
            p.is_file(),
            "{} not found: run `pnpm --filter @ovs/scene build` first",
            p.display()
        );
    }
}

fn gpu() -> bool {
    std::env::var("OVS_SCENE_GPU").is_ok_and(|v| v.trim() == "1")
}

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A project folder `name` inside a fresh temporary folder.
fn project(name: &str) -> (TempDir, PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "ovs-effect-worker-{}-{:08x}",
        std::process::id(),
        fastrand::u32(..)
    ));
    let dir = root.join(name);
    std::fs::create_dir_all(dir.join("effects")).unwrap();
    (TempDir(root), dir)
}

fn write(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn header(title: &str, settings: Value) -> String {
    let h = json!({"title": title, "about": "A test effect.", "settings": settings});
    format!("<!-- ovs-effect: {h} -->")
}

/// A shader-form page.
fn shader_page(title: &str, settings: Value, glsl: &str) -> String {
    format!(
        "{}\n<!doctype html><html><head></head><body><script>\novs.shader({{glsl: `{glsl}`}})\n</script></body></html>\n",
        header(title, settings)
    )
}

/// A free-form page whose `script` draws with `ctx` (a 2D context on `ovs.output`).
fn free_page(title: &str, script: &str) -> String {
    format!(
        "{}\n<!doctype html><html><head></head><body><script>\nconst ctx = ovs.output.getContext('2d')\n{script}\n</script></body></html>\n",
        header(title, json!([]))
    )
}

const IDENTITY: &str = "void main() { ovs_color = texture(ovs_input, ovs_uv); }";
const INVERT: &str =
    "void main() { vec4 c = texture(ovs_input, ovs_uv); ovs_color = vec4(1.0 - c.rgb, c.a); }";
const RED_ONLY: &str =
    "void main() { vec4 c = texture(ovs_input, ovs_uv); ovs_color = vec4(c.r, 0.0, 0.0, c.a); }";
/// Draws the input, then fails, holds or spins at frame `F`.
const DRAW_INPUT: &str =
    "ctx.clearRect(0, 0, ovs.output.width, ovs.output.height); ctx.drawImage(ovs.input, 0, 0)";

pub(crate) struct Rig {
    _permit: SemaphorePermit<'static>,
    transport: Transport,
    pub(crate) browser: SceneBrowser,
}

pub(crate) async fn rig(gpu: bool) -> Rig {
    prerequisites();
    let permit = CHROMES.acquire().await.unwrap();
    let transport = Transport::bind().await.unwrap();
    let browser = SceneBrowser::launch_with_allow(gpu, vec![transport.addr()])
        .await
        .unwrap();
    Rig {
        _permit: permit,
        transport,
        browser,
    }
}

fn chain(dir: &Path, pages: &[&str]) -> EffectChain {
    EffectChain {
        pages: pages
            .iter()
            .map(|p| {
                let file = if dir.join(p).is_dir() {
                    dir.join(p).join("index.html")
                } else {
                    dir.join(p)
                };
                let text = std::fs::read_to_string(file).unwrap();
                (p.to_string(), parse_effect_header(&text).unwrap())
            })
            .collect(),
    }
}

pub(crate) async fn open(
    rig: &Rig,
    dir: &Path,
    pages: &[&str],
    (w, h): (u32, u32),
    hold: Duration,
) -> Result<EffectWorker, RenderError> {
    EffectWorker::open(
        &rig.browser,
        &rig.transport,
        dir,
        &chain(dir, pages),
        w,
        h,
        30.0,
        1.0,
        hold,
        None,
    )
    .await
}

pub(crate) fn default_hold() -> Duration {
    Duration::from_millis(HOLD_TIMEOUT_MS)
}

pub(crate) fn meta(frame: i64, props: Vec<Map<String, Value>>) -> FrameMeta {
    FrameMeta {
        frame,
        time: frame as f64 / 30.0,
        source_frame: frame as f64,
        props,
        picture: None,
    }
}

/// Seeded noise; alpha rises 0..255 across each row (alpha 0 with colour under it in the first column).
fn noise(seed: u64, w: u32, h: u32) -> Vec<u8> {
    let mut rng = fastrand::Rng::with_seed(seed);
    let mut px = vec![0u8; (w * h * 4) as usize];
    rng.fill(&mut px);
    for y in 0..h {
        for x in 0..w {
            px[((y * w + x) * 4 + 3) as usize] = (x * 255 / (w - 1).max(1)) as u8;
        }
    }
    px
}

/// Seeded noise, every pixel opaque.
fn opaque(seed: u64, w: u32, h: u32) -> Vec<u8> {
    let mut px = noise(seed, w, h);
    px.chunks_mut(4).for_each(|p| p[3] = 255);
    px
}

/// The first pixel where `a` and `b` differ, for messages.
pub(crate) fn first_diff(a: &[u8], b: &[u8], w: u32) -> String {
    match a.iter().zip(b).position(|(x, y)| x != y) {
        None => "none".into(),
        Some(i) => {
            let p = i / 4;
            format!(
                "x={} y={} channel {}: {} vs {}",
                p % w as usize,
                p / w as usize,
                i % 4,
                a[i],
                b[i]
            )
        }
    }
}

fn effect_error(e: RenderError) -> (String, Option<i64>, String) {
    match e {
        RenderError::Effect {
            path,
            frame,
            message,
        } => (path, frame, message),
        other => panic!("not an effect error: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn identity_chain_is_exact() {
    let gpu = gpu();
    let rig = rig(gpu).await;
    let (_t, dir) = project("identity");
    write(
        &dir,
        "effects/identity.html",
        &shader_page("Identity", json!([]), IDENTITY),
    );
    let (w, h) = (333, 197);
    let mut worker = open(
        &rig,
        &dir,
        &["effects/identity.html"],
        (w, h),
        default_hold(),
    )
    .await
    .unwrap();
    let mut out = Vec::new();
    for f in 0..30 {
        let px = noise(f as u64 + 1, w, h);
        worker
            .draw(&meta(f, vec![Map::new()]), &px, &mut out)
            .await
            .unwrap();
        assert!(
            out == px,
            "frame {f} (gpu {gpu}) changed: {}",
            first_diff(&px, &out, w)
        );
    }
    worker.close().await;
    rig.browser.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn chain_of_two_in_order() {
    let rig = rig(false).await;
    let (_t, dir) = project("order");
    write(
        &dir,
        "effects/invert.html",
        &shader_page("Invert", json!([]), INVERT),
    );
    // A folder effect: its index.html fetches its GLSL from the folder (CORS from the opaque page) before it says it.
    write(&dir, "effects/red/red.glsl", RED_ONLY);
    write(
        &dir,
        "effects/red/index.html",
        &format!(
            "{}\n<!doctype html><html><head></head><body><script>\nconst done = ovs.hold('glsl')\nfetch('red.glsl').then((r) => r.text()).then((glsl) => {{ ovs.shader({{glsl}}); done() }})\n</script></body></html>\n",
            header("Red", json!([]))
        ),
    );
    let (w, h) = (64, 32);
    let px = noise(5, w, h);
    let mut out = Vec::new();
    let mut a = open(
        &rig,
        &dir,
        &["effects/invert.html", "effects/red"],
        (w, h),
        default_hold(),
    )
    .await
    .unwrap();
    a.draw(&meta(0, vec![Map::new(), Map::new()]), &px, &mut out)
        .await
        .unwrap();
    let inverted_then_red = out.clone();
    let mut b = open(
        &rig,
        &dir,
        &["effects/red", "effects/invert.html"],
        (w, h),
        default_hold(),
    )
    .await
    .unwrap();
    b.draw(&meta(0, vec![Map::new(), Map::new()]), &px, &mut out)
        .await
        .unwrap();
    let red_then_inverted = out.clone();
    for (i, p) in px.chunks(4).enumerate() {
        let one = &inverted_then_red[i * 4..i * 4 + 4];
        let two = &red_then_inverted[i * 4..i * 4 + 4];
        assert_eq!(one, [255 - p[0], 0, 0, p[3]], "invert then red, pixel {i}");
        assert_eq!(
            two,
            [255 - p[0], 255, 255, p[3]],
            "red then invert, pixel {i}"
        );
    }
    a.close().await;
    b.close().await;
    rig.browser.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn free_form_page_draws() {
    let rig = rig(false).await;
    let (_t, dir) = project("free");
    // The square's colour comes from a project file the page fetches itself (an opaque origin: CORS).
    write(
        &dir,
        "effects/square.json",
        r#"{"color": "rgb(0, 255, 0)"}"#,
    );
    write(
        &dir,
        "effects/square.html",
        &free_page(
            "Square",
            &format!(
                "let color = 'rgb(255, 0, 0)'\nconst done = ovs.hold('colour')\nfetch(ovs.asset('effects/square.json')).then((r) => r.json()).then((j) => {{ color = j.color; done() }}, () => done())\novs.onFrame((f) => {{ {DRAW_INPUT}; ctx.fillStyle = color; ctx.fillRect(f * 4, 0, 4, 4) }})"
            ),
        ),
    );
    let (w, h) = (48, 24);
    let mut worker = open(&rig, &dir, &["effects/square.html"], (w, h), default_hold())
        .await
        .unwrap();
    let mut out = Vec::new();
    for f in 0..5i64 {
        let px = opaque(f as u64 + 9, w, h);
        worker
            .draw(&meta(f, vec![Map::new()]), &px, &mut out)
            .await
            .unwrap();
        for y in 0..h as i64 {
            for x in 0..w as i64 {
                let i = ((y * w as i64 + x) * 4) as usize;
                let square = y < 4 && x >= f * 4 && x < f * 4 + 4;
                let want: &[u8] = if square {
                    &[0, 255, 0, 255]
                } else {
                    &px[i..i + 4]
                };
                assert_eq!(&out[i..i + 4], want, "frame {f}, x={x} y={y}");
            }
        }
    }
    worker.close().await;
    rig.browser.close().await;
}

/// A free-form step goes through 8-bit premultiplied canvases: alpha stays exact, colour lands within one visible
/// level (its difference times alpha) of the input (ruling, Task 6 review).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn free_form_alpha() {
    let rig = rig(false).await;
    let (_t, dir) = project("alpha");
    write(
        &dir,
        "effects/copy.html",
        &free_page("Copy", &format!("ovs.onFrame(() => {{ {DRAW_INPUT} }})")),
    );
    let (w, h) = (256, 16);
    let mut worker = open(&rig, &dir, &["effects/copy.html"], (w, h), default_hold())
        .await
        .unwrap();
    let px = noise(21, w, h);
    let mut out = Vec::new();
    worker
        .draw(&meta(0, vec![Map::new()]), &px, &mut out)
        .await
        .unwrap();
    let mut worst: f64 = 0.0;
    for (i, (a, b)) in px.chunks(4).zip(out.chunks(4)).enumerate() {
        assert_eq!(a[3], b[3], "alpha of pixel {i}");
        for c in 0..3 {
            let seen = (a[c] as f64 - b[c] as f64).abs() * a[3] as f64 / 255.0;
            worst = worst.max(seen);
        }
    }
    assert!(worst <= 1.0, "a colour moved {worst:.2} visible levels");
    worker.close().await;
    rig.browser.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn props_reach_uniforms() {
    let rig = rig(false).await;
    let (_t, dir) = project("props");
    write(
        &dir,
        "effects/fade.html",
        &shader_page(
            "Fade",
            json!([{"name": "strength", "kind": "number", "min": 0, "max": 1, "default": 0}]),
            "void main() { vec4 c = texture(ovs_input, ovs_uv); ovs_color = vec4(mix(c.rgb, vec3(1.0), strength), c.a); }",
        ),
    );
    let (w, h) = (16, 8);
    let mut worker = open(&rig, &dir, &["effects/fade.html"], (w, h), default_hold())
        .await
        .unwrap();
    let px: Vec<u8> = [0u8, 0, 0, 255].repeat((w * h) as usize);
    let mut out = Vec::new();
    let mut last = None;
    for f in 0..5i64 {
        // `strength` keyed 0 → 1 over frames 0..4.
        let strength = f as f64 / 4.0;
        let mut props = Map::new();
        props.insert("strength".into(), json!(strength));
        worker
            .draw(&meta(f, vec![props]), &px, &mut out)
            .await
            .unwrap();
        let want = (strength * 255.0).round() as i32;
        assert!(
            (out[0] as i32 - want).abs() <= 1,
            "frame {f}: {} not {want}",
            out[0]
        );
        assert_eq!(out[3], 255);
        assert_ne!(Some(out[0]), last, "frame {f} looks like the last one");
        last = Some(out[0]);
    }
    worker.close().await;
    rig.browser.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_broken_page_names_effect_and_frame() {
    let rig = rig(false).await;
    let (_t, dir) = project("broken");
    write(
        &dir,
        "effects/identity.html",
        &shader_page("Identity", json!([]), IDENTITY),
    );
    write(
        &dir,
        "effects/broken.html",
        &free_page(
            "Broken",
            &format!(
                "ovs.onFrame((f) => {{ if (f === 3) throw new Error('broken on purpose'); {DRAW_INPUT} }})"
            ),
        ),
    );
    write(
        &dir,
        "effects/hold.html",
        &free_page(
            "Hold",
            &format!("ovs.onFrame((f) => {{ if (f === 1) ovs.hold('forever'); {DRAW_INPUT} }})"),
        ),
    );
    write(
        &dir,
        "effects/spin.html",
        &free_page(
            "Spin",
            &format!("ovs.onFrame((f) => {{ if (f === 1) {{ for (;;) {{}} }} {DRAW_INPUT} }})"),
        ),
    );
    write(
        &dir,
        "effects/spin-load.html",
        &free_page("Spin while loading", "for (;;) {}"),
    );
    let (w, h) = (32, 16);
    let px = opaque(3, w, h);
    let mut out = Vec::new();

    // Throws at frame 3, second in the chain: the error names it (not the first effect) and frame 3.
    let mut worker = open(
        &rig,
        &dir,
        &["effects/identity.html", "effects/broken.html"],
        (w, h),
        default_hold(),
    )
    .await
    .unwrap();
    for f in 0..3 {
        worker
            .draw(&meta(f, vec![Map::new(), Map::new()]), &px, &mut out)
            .await
            .unwrap();
    }
    let e = worker
        .draw(&meta(3, vec![Map::new(), Map::new()]), &px, &mut out)
        .await
        .unwrap_err();
    assert_eq!(e.code(), "EffectError");
    let text = e.to_string();
    let (path, frame, message) = effect_error(e);
    assert_eq!(
        (path.as_str(), frame),
        ("effects/broken.html", Some(3)),
        "{message}"
    );
    assert!(message.contains("broken on purpose"), "{message}");
    assert!(
        text.contains("effects/broken.html") && text.contains("frame 3"),
        "{text}"
    );
    // A broken worker draws nothing more.
    assert!(
        worker
            .draw(&meta(4, vec![Map::new(), Map::new()]), &px, &mut out)
            .await
            .is_err()
    );

    // Holds forever at frame 1: fails at the (2 s) hold timeout, named.
    let hold = Duration::from_secs(2);
    let mut worker = open(&rig, &dir, &["effects/hold.html"], (w, h), hold)
        .await
        .unwrap();
    worker
        .draw(&meta(0, vec![Map::new()]), &px, &mut out)
        .await
        .unwrap();
    let t = Instant::now();
    let e = worker
        .draw(&meta(1, vec![Map::new()]), &px, &mut out)
        .await
        .unwrap_err();
    let took = t.elapsed();
    let (path, frame, message) = effect_error(e);
    assert_eq!(
        (path.as_str(), frame),
        ("effects/hold.html", Some(1)),
        "{message}"
    );
    assert!(took < hold * 2, "took {took:?}: {message}");

    // Never yields at frame 1, second in the chain (it may hold the host's own thread): the worker still names it
    // (not the chain) and the frame, and the render does not hang.
    let pair = ["effects/identity.html", "effects/spin.html"];
    let mut worker = open(&rig, &dir, &pair, (w, h), hold).await.unwrap();
    worker
        .draw(&meta(0, vec![Map::new(); 2]), &px, &mut out)
        .await
        .unwrap();
    let t = Instant::now();
    let e = worker
        .draw(&meta(1, vec![Map::new(); 2]), &px, &mut out)
        .await
        .unwrap_err();
    let took = t.elapsed();
    let (path, frame, message) = effect_error(e);
    assert_eq!(
        (path.as_str(), frame),
        ("effects/spin.html", Some(1)),
        "{message}"
    );
    assert!(took < Duration::from_secs(15), "took {took:?}: {message}");
    drop(worker);

    // Never yields while it loads, second in the chain: opening fails naming it (not the page beside it, which the
    // held thread kept from answering), and does not hang.
    let pair = ["effects/identity.html", "effects/spin-load.html"];
    let t = Instant::now();
    let e = open(&rig, &dir, &pair, (w, h), hold).await.err().unwrap();
    let took = t.elapsed();
    let (path, frame, message) = effect_error(e);
    assert_eq!(
        (path.as_str(), frame),
        ("effects/spin-load.html", None),
        "{message}"
    );
    assert!(took < Duration::from_secs(15), "took {took:?}: {message}");

    // The browser is still good for the next chain.
    let mut worker = open(
        &rig,
        &dir,
        &["effects/identity.html"],
        (w, h),
        default_hold(),
    )
    .await
    .unwrap();
    worker
        .draw(&meta(0, vec![Map::new()]), &px, &mut out)
        .await
        .unwrap();
    assert!(out == px);
    worker.close().await;

    // A page that is not there is named before Chrome is asked for anything.
    let missing = EffectChain {
        pages: vec![(
            "effects/gone.html".into(),
            chain(&dir, &["effects/identity.html"]).pages[0].1.clone(),
        )],
    };
    let e = EffectWorker::open(
        &rig.browser,
        &rig.transport,
        &dir,
        &missing,
        w,
        h,
        30.0,
        1.0,
        hold,
        None,
    )
    .await
    .err()
    .unwrap();
    let (path, frame, _) = effect_error(e);
    assert_eq!((path.as_str(), frame), ("effects/gone.html", None));
    rig.browser.close().await;
}

/// A host held by a page that never yields is found by its silence, not by the chain's summed timeouts: named within
/// a few seconds of the host's own page wait however long the chain is. A cancel is prompt while the host is held,
/// drawing or opening.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_held_host_is_named_soon_and_cancel_is_prompt() {
    let rig = rig(false).await;
    let (_t, dir) = project("held");
    write(
        &dir,
        "effects/identity.html",
        &shader_page("Identity", json!([]), IDENTITY),
    );
    write(
        &dir,
        "effects/spin.html",
        &free_page(
            "Spin",
            &format!("ovs.onFrame((f) => {{ if (f === 1) {{ for (;;) {{}} }} {DRAW_INPUT} }})"),
        ),
    );
    write(
        &dir,
        "effects/spin-load.html",
        &free_page("Spin while loading", "for (;;) {}"),
    );
    let (w, h) = (16, 8);
    let px = opaque(4, w, h);
    let mut out = Vec::new();

    // Four effects at a 2 s hold: the reply timeout is 4 × 4 s + 2 s = 18 s; the host's silence is noticed after
    // its own page wait (4 s).
    let hold = Duration::from_secs(2);
    let chain4 = [
        "effects/identity.html",
        "effects/identity.html",
        "effects/identity.html",
        "effects/spin.html",
    ];
    let mut worker = open(&rig, &dir, &chain4, (w, h), hold).await.unwrap();
    worker
        .draw(&meta(0, vec![Map::new(); 4]), &px, &mut out)
        .await
        .unwrap();
    let t = Instant::now();
    let e = worker
        .draw(&meta(1, vec![Map::new(); 4]), &px, &mut out)
        .await
        .unwrap_err();
    let took = t.elapsed();
    let (path, frame, message) = effect_error(e);
    assert_eq!(
        (path.as_str(), frame),
        ("effects/spin.html", Some(1)),
        "{message}"
    );
    assert!(took < Duration::from_secs(10), "took {took:?}: {message}");
    drop(worker);

    // Cancelled while the host is held (the default 30 s hold: nothing else would end the wait soon).
    let cancel = ovs_render::scene::CancellationToken::new();
    let mut worker = EffectWorker::open(
        &rig.browser,
        &rig.transport,
        &dir,
        &chain(&dir, &["effects/spin.html"]),
        w,
        h,
        30.0,
        1.0,
        default_hold(),
        Some(&cancel),
    )
    .await
    .unwrap();
    worker
        .draw(&meta(0, vec![Map::new()]), &px, &mut out)
        .await
        .unwrap();
    let c = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        c.cancel();
    });
    let t = Instant::now();
    let e = worker
        .draw(&meta(1, vec![Map::new()]), &px, &mut out)
        .await
        .unwrap_err();
    assert!(matches!(e, RenderError::Cancelled), "{e:?}");
    assert!(
        t.elapsed() < Duration::from_secs(3),
        "took {:?}",
        t.elapsed()
    );
    assert!(
        worker
            .draw(&meta(2, vec![Map::new()]), &px, &mut out)
            .await
            .is_err()
    );
    drop(worker);

    // Cancelled while opening a host a page holds as it loads.
    let cancel = ovs_render::scene::CancellationToken::new();
    let c = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        c.cancel();
    });
    let t = Instant::now();
    let e = EffectWorker::open(
        &rig.browser,
        &rig.transport,
        &dir,
        &chain(&dir, &["effects/spin-load.html"]),
        w,
        h,
        30.0,
        1.0,
        default_hold(),
        Some(&cancel),
    )
    .await
    .err()
    .unwrap();
    assert!(matches!(e, RenderError::Cancelled), "{e:?}");
    assert!(
        t.elapsed() < Duration::from_secs(3),
        "took {:?}",
        t.elapsed()
    );
    rig.browser.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn korean_paths_serve_the_page() {
    let rig = rig(false).await;
    let (_t, dir) = project("효과 테스트");
    write(
        &dir,
        "effects/글리치 효과.html",
        &shader_page("글리치", json!([]), INVERT),
    );
    let (w, h) = (20, 10);
    let mut worker = open(
        &rig,
        &dir,
        &["effects/글리치 효과.html"],
        (w, h),
        default_hold(),
    )
    .await
    .unwrap();
    let px = noise(8, w, h);
    let mut out = Vec::new();
    worker
        .draw(&meta(0, vec![Map::new()]), &px, &mut out)
        .await
        .unwrap();
    for (i, (a, b)) in px.chunks(4).zip(out.chunks(4)).enumerate() {
        assert_eq!(b, [255 - a[0], 255 - a[1], 255 - a[2], a[3]], "pixel {i}");
    }
    worker.close().await;
    rig.browser.close().await;
}

/// Another loopback listener that answers HTTP and WebSocket and counts who got through.
async fn other_listener() -> (u16, Arc<AtomicUsize>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(AtomicUsize::new(0));
    let s = seen.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = l.accept().await {
            s.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let _ = tokio_tungstenite::accept_async(tcp).await;
            });
        }
    });
    (port, seen)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn page_cannot_reach_other_loopback() {
    let rig = rig(false).await;
    let (_t, dir) = project("net");
    let (port, seen) = other_listener().await;
    let pump = rig.transport.addr();
    // Each try writes 255 when it failed, 0 when it got through (128: no answer at all), into the first pixel.
    let script = format!(
        r#"const results = [128, 128, 128]
const done = ovs.hold('net')
const socket = (url) => new Promise((ok) => {{
  let s
  try {{ s = new WebSocket(url) }} catch (e) {{ return ok(255) }}
  s.onopen = () => {{ s.close(); ok(0) }}
  s.onerror = () => ok(255)
  setTimeout(() => ok(128), 10000)
}})
Promise.all([
  fetch('http://127.0.0.1:{port}/').then(() => 0, () => 255),
  socket('ws://127.0.0.1:{port}/'),
  socket('ws://{pump}/0123456789abcdef0123456789abcdef'),
]).then((r) => {{ results.splice(0, 3, ...r); done() }})
ovs.onFrame(() => {{ const d = ctx.createImageData(1, 1); d.data.set([results[0], results[1], results[2], 255]); ctx.putImageData(d, 0, 0) }})"#
    );
    write(&dir, "effects/net.html", &free_page("Net", &script));
    let (w, h) = (4, 4);
    let refused_before = rig.transport.refused();
    let mut worker = open(&rig, &dir, &["effects/net.html"], (w, h), default_hold())
        .await
        .unwrap();
    let mut out = Vec::new();
    worker
        .draw(&meta(0, vec![Map::new()]), &opaque(1, w, h), &mut out)
        .await
        .unwrap();
    assert_eq!(
        &out[..4],
        [255, 255, 255, 255],
        "fetch, other socket, pump with a made-up token"
    );
    assert_eq!(
        seen.load(Ordering::SeqCst),
        0,
        "the other listener was reached"
    );
    assert!(
        rig.transport.refused() > refused_before,
        "the pump never saw the page's try"
    );
    worker.close().await;
    rig.browser.close().await;
}

/// The pump takes one connection per token, from the scene origin only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_opens_one_connection() {
    let transport = Transport::bind().await.unwrap();
    let token = transport.new_token().unwrap();
    let connect = |origin: Option<&'static str>, token: String| {
        let addr = transport.addr();
        async move {
            let mut req = format!("ws://{addr}/{token}")
                .into_client_request()
                .unwrap();
            if let Some(o) = origin {
                req.headers_mut().insert("origin", o.parse().unwrap());
            }
            let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
            tokio_tungstenite::client_async(req, tcp).await
        }
    };
    let scene = Some("http://ovs-scene.invalid");
    // Not from the scene origin (an effect page is an opaque origin: "null"): refused, the token kept.
    assert!(connect(Some("null"), token.clone()).await.is_err());
    assert!(connect(None, token.clone()).await.is_err());
    let (mut client, _) = connect(scene, token.clone()).await.unwrap();
    let mut server = transport.accept_for(&token).await.unwrap();
    // The same token again, and one never given out: refused.
    assert!(connect(scene, token.clone()).await.is_err());
    assert!(
        connect(scene, "0123456789abcdef0123456789abcdef".into())
            .await
            .is_err()
    );
    // The server counts a refusal once its side of the handshake is over, which may be after the client's.
    let t = Instant::now();
    while transport.refused() < 4 && t.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(transport.refused(), 4);
    // A big frame (above tungstenite's 16 MiB default) goes through whole.
    let big = vec![7u8; 3840 * 2160 * 4];
    client
        .send(tokio_tungstenite::tungstenite::Message::Binary(
            big.clone().into(),
        ))
        .await
        .unwrap();
    match server.next().await {
        Some(Ok(tokio_tungstenite::tungstenite::Message::Binary(b))) => assert!(b[..] == big[..]),
        other => panic!("{other:?}"),
    }
}

/// Frames a second through one browser on the GPU, 1080p and 4K, 1/2/4/6 host pages at once (identity shader).
/// `cargo test --release -p ovs-render --test all effect_worker_rate -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "speed probe: run by hand in release"]
async fn effect_worker_rate() {
    let (_t, dir) = project("rate");
    write(
        &dir,
        "effects/identity.html",
        &shader_page("Identity", json!([]), IDENTITY),
    );
    println!("| size | pages | fps total |");
    println!("|---|---|---|");
    for (w, h, name, frames) in [(1920u32, 1080u32, "1080p", 60i64), (3840, 2160, "4K", 20)] {
        for pages in [1usize, 2, 4, 6] {
            let rig = rig(true).await;
            let mut workers = Vec::new();
            for _ in 0..pages {
                workers.push(
                    open(
                        &rig,
                        &dir,
                        &["effects/identity.html"],
                        (w, h),
                        default_hold(),
                    )
                    .await
                    .unwrap(),
                );
            }
            let px = Arc::new(opaque(4, w, h));
            let run = |mut worker: EffectWorker, px: Arc<Vec<u8>>, n: i64| {
                tokio::spawn(async move {
                    let mut out = Vec::new();
                    for f in 0..n {
                        worker
                            .draw(&meta(f, vec![Map::new()]), &px, &mut out)
                            .await
                            .unwrap();
                    }
                    worker
                })
            };
            // Warm up, then time.
            let warm: Vec<_> = workers.drain(..).map(|wk| run(wk, px.clone(), 3)).collect();
            for t in warm {
                workers.push(t.await.unwrap());
            }
            let start = Instant::now();
            let timed: Vec<_> = workers
                .drain(..)
                .map(|wk| run(wk, px.clone(), frames))
                .collect();
            for t in timed {
                workers.push(t.await.unwrap());
            }
            let fps = (frames as f64 * pages as f64) / start.elapsed().as_secs_f64();
            println!("| {name} | {pages} | {fps:.1} |");
            drop(workers);
            rig.browser.close().await;
        }
    }
}
