//! Effect pages, stage 3 Task 1 spike (ovs-dev `docs/superpowers/plans/2026-12-18-effect-pages.md`): the render's
//! raw-RGBA transport, measured with OVS's own chrome-headless-shell and flags. A pump-side listener on 127.0.0.1
//! (the only loopback address the scene proxy lets the page reach, `SceneBrowser::launch_with_allow`) sends each frame
//! as one text message and one binary message of `W·H·4` bytes; the host page uploads it with `texSubImage2D`, draws
//! an identity shader into a framebuffer, `readPixels` it and sends the bytes back.
//!
//! Probes, not checks of OVS code: every test is `#[ignore]`, run by hand, one at a time, in release for the rates
//! (a debug build unmasks the page's frames far slower):
//! `cargo test --release -p ovs-render --test all effect_probe -- --ignored --nocapture --test-threads=1`.
//! The numbers of 2026-12-18 and the rulings drawn from them: the effect pages SDD ledger (Task 1 report).
use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::fetch::{
    EnableParams, EventRequestPaused, FailRequestParams, FulfillRequestParams, HeaderEntry,
    RequestPattern, RequestStage,
};
use chromiumoxide::cdp::browser_protocol::network::ErrorReason;
use chromiumoxide::cdp::js_protocol::runtime::EvaluateParams;
use futures::{SinkExt, StreamExt};
use ovs_render::scene::SceneBrowser;
use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Bytes, Message};

type Ws = WebSocketStream<TcpStream>;

/// Where the host page is served (the render's synthetic origin, as scene pages are).
const HOST_URL: &str = "http://ovs-scene.invalid/__ovs__/effect-host.html";

/// The host: one WebGL2 context, an RGBA8 input texture and an RGBA8 framebuffer. `ovs_uv` is the texture coordinate
/// (row 0 = the first row sent = the picture's top), and the framebuffer's row `j` samples texture row `j`, so
/// `readPixels` (which starts at framebuffer row 0) returns the rows top-down with no swap on either side.
const HOST_HTML: &str = r#"<!doctype html><html><body><script>
const q = new URLSearchParams(location.search);
const W = +q.get('w'), H = +q.get('h');
const cv = document.createElement('canvas'); cv.width = W; cv.height = H;
const gl = cv.getContext('webgl2', {alpha: true, premultipliedAlpha: false, antialias: false, depth: false,
  stencil: false, preserveDrawingBuffer: false});
const dbg = gl.getExtension('WEBGL_debug_renderer_info');
window.ovsRenderer = dbg ? gl.getParameter(dbg.UNMASKED_RENDERER_WEBGL) : gl.getParameter(gl.RENDERER);
gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
gl.pixelStorei(gl.PACK_ALIGNMENT, 1);
gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, false);
gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL, gl.NONE);
function tex() {
  const t = gl.createTexture();
  gl.bindTexture(gl.TEXTURE_2D, t);
  gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA8, W, H);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  return t;
}
const src = tex(), dst = tex();
const fb = gl.createFramebuffer();
gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, dst, 0);
function shader(kind, text) {
  const s = gl.createShader(kind); gl.shaderSource(s, text); gl.compileShader(s);
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s));
  return s;
}
const prog = gl.createProgram();
gl.attachShader(prog, shader(gl.VERTEX_SHADER, `#version 300 es
out vec2 ovs_uv;
void main() { vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2); ovs_uv = p; gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0); }`));
gl.attachShader(prog, shader(gl.FRAGMENT_SHADER, `#version 300 es
precision highp float;
uniform sampler2D ovs_input; in vec2 ovs_uv; out vec4 ovs_color;
void main() { ovs_color = texture(ovs_input, ovs_uv); }`));
gl.linkProgram(prog);
if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(prog));
gl.disable(gl.BLEND);
const out = new Uint8Array(W * H * 4);
let busy = 0, n = 0, small = false;
const ws = new WebSocket(q.get('ws'));
ws.binaryType = 'arraybuffer';
window.ovsReady = new Promise((ok, no) => { ws.onopen = () => ok('open'); ws.onerror = () => no(new Error('socket failed')); });
ws.onmessage = (e) => {
  if (typeof e.data === 'string') {
    const m = JSON.parse(e.data);
    if (m.stats) { ws.send(JSON.stringify({busy, n})); busy = 0; n = 0; }
    // Direction probes: `small` answers each frame with 4 bytes (inbound only); `pull` sends a frame unasked (outbound only).
    if (m.small !== undefined) small = m.small;
    if (m.pull) ws.send(out);
    return;
  }
  const t0 = performance.now();
  const px = new Uint8Array(e.data);
  if (px.length !== W * H * 4) { ws.send(JSON.stringify({error: 'got ' + px.length + ' bytes', effect: 'probe'})); return; }
  gl.activeTexture(gl.TEXTURE0);
  gl.bindTexture(gl.TEXTURE_2D, src);
  gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, W, H, gl.RGBA, gl.UNSIGNED_BYTE, px);
  gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
  gl.viewport(0, 0, W, H);
  gl.useProgram(prog);
  gl.drawArrays(gl.TRIANGLES, 0, 3);
  gl.readPixels(0, 0, W, H, gl.RGBA, gl.UNSIGNED_BYTE, out);
  busy += performance.now() - t0; n++;
  ws.send(small ? out.subarray(0, 4) : out);
};
// A second socket to the same address and token: the pump must refuse it.
window.ovsSecond = (url) => new Promise((ok) => {
  const s = new WebSocket(url || q.get('ws'));
  s.onopen = () => { ok('open'); s.close(); };
  s.onerror = () => ok('refused');
  s.onclose = () => ok('refused');
  setTimeout(() => ok('timeout'), 15000);
});
</script></body></html>"#;

/// The pump's listener: one address, one random token per page, each token taken once; every other connection is
/// refused at the handshake (403).
struct Pump {
    addr: SocketAddr,
    pending: Arc<Mutex<HashSet<String>>>,
    refused: Arc<AtomicUsize>,
    sockets: mpsc::UnboundedReceiver<(String, Ws)>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Pump {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn ws_config() -> WebSocketConfig {
    // tungstenite's default frame limit is 16 MiB; Chrome sends a 4K frame (33 MB) as one WebSocket frame.
    WebSocketConfig::default()
        .max_frame_size(Some(256 << 20))
        .max_message_size(Some(256 << 20))
}

async fn listen() -> Pump {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pending: Arc<Mutex<HashSet<String>>> = Arc::default();
    let refused = Arc::new(AtomicUsize::new(0));
    let (tx, sockets) = mpsc::unbounded_channel();
    let (p, r) = (pending.clone(), refused.clone());
    let task = tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let _ = tcp.set_nodelay(true);
            let (p, r, tx) = (p.clone(), r.clone(), tx.clone());
            tokio::spawn(async move {
                let taken = Arc::new(Mutex::new(None::<String>));
                let t = taken.clone();
                let check =
                    move |req: &Request, res: Response| -> Result<Response, ErrorResponse> {
                        let token = req.uri().path().trim_start_matches('/').to_string();
                        if p.lock().unwrap().remove(&token) {
                            *t.lock().unwrap() = Some(token);
                            Ok(res)
                        } else {
                            let mut e = ErrorResponse::new(Some("refused".into()));
                            *e.status_mut() = StatusCode::FORBIDDEN;
                            Err(e)
                        }
                    };
                match tokio_tungstenite::accept_hdr_async_with_config(tcp, check, Some(ws_config()))
                    .await
                {
                    Ok(ws) => {
                        let token = taken.lock().unwrap().take().unwrap();
                        let _ = tx.send((token, ws));
                    }
                    Err(_) => {
                        r.fetch_add(1, Ordering::SeqCst);
                    }
                }
            });
        }
    });
    Pump {
        addr,
        pending,
        refused,
        sockets,
        task,
    }
}

impl Pump {
    fn token(&self) -> String {
        let t = format!("{:016x}{:016x}", fastrand::u64(..), fastrand::u64(..));
        self.pending.lock().unwrap().insert(t.clone());
        t
    }
    fn url(&self, token: &str) -> String {
        format!("ws://{}/{token}", self.addr)
    }
}

/// Serves the host page at [`HOST_URL`] and fails every other request (as `sandbox.rs` does for a scene page).
async fn serve_host(page: &Page) -> tokio::task::JoinHandle<()> {
    let mut events = page.event_listener::<EventRequestPaused>().await.unwrap();
    page.execute(EnableParams {
        patterns: Some(vec![RequestPattern {
            url_pattern: Some("*".into()),
            resource_type: None,
            request_stage: Some(RequestStage::Request),
        }]),
        handle_auth_requests: None,
    })
    .await
    .unwrap();
    let page = page.clone();
    tokio::spawn(async move {
        while let Some(ev) = events.next().await {
            let is_host = ev.request.url.split('?').next() == Some(HOST_URL);
            if is_host {
                use base64::Engine as _;
                let mut p = FulfillRequestParams::new(ev.request_id.clone(), 200);
                p.response_headers = Some(vec![HeaderEntry::new(
                    "content-type".to_string(),
                    "text/html; charset=utf-8".to_string(),
                )]);
                p.body = Some(
                    base64::engine::general_purpose::STANDARD
                        .encode(HOST_HTML)
                        .into(),
                );
                let _ = page.execute(p).await;
            } else {
                let _ = page
                    .execute(FailRequestParams::new(
                        ev.request_id.clone(),
                        ErrorReason::BlockedByClient,
                    ))
                    .await;
            }
        }
    })
}

async fn eval(page: &Page, expr: &str) -> Result<serde_json::Value, String> {
    let params = EvaluateParams::builder()
        .expression(expr)
        .await_promise(true)
        .return_by_value(true)
        .build()
        .map_err(|e| e.to_string())?;
    let res = page.execute(params).await.map_err(|e| e.to_string())?;
    if let Some(d) = &res.result.exception_details {
        return Err(d
            .exception
            .as_ref()
            .and_then(|e| e.description.clone())
            .unwrap_or_else(|| d.text.clone()));
    }
    Ok(res.result.result.value.clone().unwrap_or_default())
}

/// One host page with its socket.
struct Host {
    page: Page,
    ws: Ws,
    _serve: tokio::task::JoinHandle<()>,
}

async fn open_host(browser: &SceneBrowser, pump: &mut Pump, w: u32, h: u32) -> Host {
    let page = browser.new_page().await.unwrap();
    let serve = serve_host(&page).await;
    let token = pump.token();
    let url = url::Url::parse_with_params(
        HOST_URL,
        &[
            ("w", w.to_string()),
            ("h", h.to_string()),
            ("ws", pump.url(&token)),
        ],
    )
    .unwrap();
    page.goto(url.as_str()).await.unwrap();
    let opened = tokio::time::timeout(Duration::from_secs(20), eval(&page, "window.ovsReady"))
        .await
        .expect("socket timed out");
    assert_eq!(opened, Ok(serde_json::json!("open")), "host socket");
    let (got, ws) = tokio::time::timeout(Duration::from_secs(5), pump.sockets.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got, token);
    Host {
        page,
        ws,
        _serve: serve,
    }
}

/// Sends one frame (a text message then the pixels) and waits for the page's pixels.
async fn round(ws: &mut Ws, f: u32, px: Bytes) -> Bytes {
    let meta = format!(r#"{{"f":{f},"t":{},"sf":{f},"props":[]}}"#, f as f64 / 30.0);
    ws.feed(Message::text(meta)).await.unwrap();
    ws.send(Message::Binary(px)).await.unwrap();
    loop {
        match ws.next().await {
            Some(Ok(Message::Binary(b))) => return b,
            Some(Ok(Message::Text(t))) => panic!("page error: {t}"),
            Some(Ok(_)) => continue,
            other => panic!("socket closed: {other:?}"),
        }
    }
}

/// `frames` frames with up to `depth` of them sent before the first reply comes back (1: lock-step, as `round`).
async fn pipelined(ws: &mut Ws, frames: u32, depth: u32, px: &Bytes) {
    let send = |f: u32| {
        let meta = format!(r#"{{"f":{f},"t":{},"sf":{f},"props":[]}}"#, f as f64 / 30.0);
        [Message::text(meta), Message::Binary(px.clone())]
    };
    let mut sent = 0;
    while sent < frames.min(depth.max(1)) {
        for m in send(sent) {
            ws.send(m).await.unwrap();
        }
        sent += 1;
    }
    let mut got = 0;
    while got < frames {
        match ws.next().await {
            Some(Ok(Message::Binary(_))) => {
                got += 1;
                if sent < frames {
                    for m in send(sent) {
                        ws.send(m).await.unwrap();
                    }
                    sent += 1;
                }
            }
            Some(Ok(Message::Text(t))) => panic!("page error: {t}"),
            Some(Ok(_)) => {}
            other => panic!("socket closed: {other:?}"),
        }
    }
}

async fn stats(ws: &mut Ws) -> (f64, u32) {
    ws.send(Message::text(r#"{"stats":1}"#)).await.unwrap();
    loop {
        if let Some(Ok(Message::Text(t))) = ws.next().await {
            let v: serde_json::Value = serde_json::from_str(&t).unwrap();
            return (v["busy"].as_f64().unwrap(), v["n"].as_u64().unwrap() as u32);
        }
    }
}

/// Seeded noise; alpha rises 0..255 across each row, so the first column is alpha 0 with colour under it.
fn noise(seed: u64, w: u32, h: u32) -> Vec<u8> {
    let mut rng = fastrand::Rng::with_seed(seed);
    let mut px = vec![0u8; (w * h * 4) as usize];
    rng.fill(&mut px);
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4 + 3) as usize;
            px[i] = (x * 255 / (w - 1).max(1)) as u8;
        }
    }
    px
}

async fn exact(gpu: bool, w: u32, h: u32, frames: u32) {
    let mut pump = listen().await;
    let browser = SceneBrowser::launch_with_allow(gpu, vec![pump.addr])
        .await
        .unwrap();
    let mut host = open_host(&browser, &mut pump, w, h).await;
    let renderer = eval(&host.page, "window.ovsRenderer").await.unwrap();
    let mut bad = 0;
    for f in 0..frames {
        let px = noise(f as u64 + 1, w, h);
        let back = round(&mut host.ws, f, Bytes::from(px.clone())).await;
        assert_eq!(back.len(), px.len());
        if back[..] != px[..] {
            let i = back.iter().zip(&px).position(|(a, b)| a != b).unwrap();
            let p = i / 4;
            println!(
                "  frame {f}: first difference at x={} y={} channel {} (sent {}, got {})",
                p % w as usize,
                p / w as usize,
                i % 4,
                px[i],
                back[i]
            );
            bad += 1;
        }
    }
    println!("exact gpu={gpu} {w}x{h} renderer={renderer}: {bad} of {frames} frames differ");
    assert_eq!(bad, 0, "frames came back changed");
    browser.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "probe: run by hand"]
async fn probe_rgba_round_trip_is_exact() {
    for gpu in [true, false] {
        exact(gpu, 1920, 1080, 60).await;
        exact(gpu, 333, 197, 10).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "probe: run by hand"]
async fn probe_second_connection_is_refused() {
    let mut pump = listen().await;
    let browser = SceneBrowser::launch_with_allow(true, vec![pump.addr])
        .await
        .unwrap();
    let host = open_host(&browser, &mut pump, 64, 64).await;
    // The same address and token again.
    let second = eval(&host.page, "window.ovsSecond()").await.unwrap();
    // Another made-up token on the same address.
    let other = format!("window.ovsSecond('ws://{}/0123456789abcdef')", pump.addr);
    let third = eval(&host.page, &other).await.unwrap();
    println!(
        "second socket: {second}; other token: {third}; refused at the handshake: {}",
        pump.refused.load(Ordering::SeqCst)
    );
    assert_eq!(second, serde_json::json!("refused"));
    assert_eq!(third, serde_json::json!("refused"));
    browser.close().await;

    // Without the address in the proxy's allow list the page cannot reach the listener at all.
    let mut pump = listen().await;
    let browser = SceneBrowser::launch_gpu(true).await.unwrap();
    let page = browser.new_page().await.unwrap();
    let _serve = serve_host(&page).await;
    let token = pump.token();
    let url = url::Url::parse_with_params(
        HOST_URL,
        &[
            ("w", "8".into()),
            ("h", "8".into()),
            ("ws", pump.url(&token)),
        ],
    )
    .unwrap();
    page.goto(url.as_str()).await.unwrap();
    let r = eval(&page, "window.ovsReady").await;
    println!("without allow: {r:?}");
    assert!(
        r.is_err(),
        "the proxy let the page reach a loopback address it was not given"
    );
    assert!(pump.sockets.try_recv().is_err());
    browser.close().await;
}

/// Memory (working set) of every chrome-headless-shell process now.
fn chrome_memory() -> u64 {
    let Ok(mut sys) = sysinfo::System::new() else {
        return 0;
    };
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    sys.processes()
        .values()
        .filter(|p| {
            p.name()
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("chrome-headless-shell")
        })
        .map(|p| p.memory())
        .sum()
}

/// Runs `frames` frames through every host at once; total frames per second, and the page's own share (upload, draw,
/// readPixels) in ms a frame.
async fn run_all(
    hosts: Vec<Host>,
    w: u32,
    h: u32,
    frames: u32,
    depth: u32,
) -> (f64, f64, Vec<Host>) {
    let px = Bytes::from(noise(7, w, h));
    let mut tasks = Vec::new();
    for mut host in hosts {
        let px = px.clone();
        tasks.push(tokio::spawn(async move {
            for f in 0..3 {
                round(&mut host.ws, f, px.clone()).await;
            }
            stats(&mut host.ws).await;
            host
        }));
    }
    let mut hosts = Vec::new();
    for t in tasks {
        hosts.push(t.await.unwrap());
    }
    let start = Instant::now();
    let mut tasks = Vec::new();
    for mut host in hosts {
        let px = px.clone();
        tasks.push(tokio::spawn(async move {
            pipelined(&mut host.ws, frames, depth, &px).await;
            let s = stats(&mut host.ws).await;
            (host, s)
        }));
    }
    let mut hosts = Vec::new();
    let mut busy = 0.0;
    let mut n = 0;
    for t in tasks {
        let (host, (b, k)) = t.await.unwrap();
        busy += b;
        n += k;
        hosts.push(host);
    }
    let secs = start.elapsed().as_secs_f64();
    (
        (frames as f64 * hosts.len() as f64) / secs,
        busy / n.max(1) as f64,
        hosts,
    )
}

const SIZES: [(u32, u32, &str, u32); 2] = [(1920, 1080, "1080p", 60), (3840, 2160, "4K", 20)];

/// Prints one row per pipelining depth (1: lock-step; 2: the next frame is sent before the reply comes back).
async fn measure(
    label: &str,
    name: &str,
    hosts: Vec<Host>,
    size: (u32, u32, u32),
    mem: &dyn Fn() -> f64,
) -> Vec<Host> {
    let (w, h, frames) = size;
    let pages = hosts.len();
    let mut hosts = hosts;
    for depth in [1, 2] {
        let (fps, page_ms, back) = run_all(hosts, w, h, frames, depth).await;
        hosts = back;
        let mem = mem();
        println!(
            "| {label} | {name} | {pages} | {depth} | {fps:.1} | {:.1} | {page_ms:.1} | {:.0} (total {mem:.0}) |",
            fps / pages as f64,
            mem / pages as f64
        );
    }
    hosts
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "probe: run by hand"]
async fn probe_rate() {
    // `OVS_PROBE_QUICK=1`: one page on the GPU only (to compare transport changes quickly).
    let quick = std::env::var("OVS_PROBE_QUICK").is_ok_and(|v| v == "1");
    println!(
        "| where | size | pages | depth | fps total | fps a page | page ms a frame | MB a page |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    let modes: &[bool] = if quick { &[true] } else { &[true, false] };
    for &gpu in modes {
        let counts: &[usize] = match (quick, gpu) {
            (true, _) => &[1],
            (false, true) => &[1, 2, 4, 6],
            (false, false) => &[1, 4],
        };
        for (w, h, name, frames) in SIZES {
            for &pages in counts {
                let mut pump = listen().await;
                let before = chrome_memory();
                let browser = SceneBrowser::launch_with_allow(gpu, vec![pump.addr])
                    .await
                    .unwrap();
                let mut hosts = Vec::new();
                for _ in 0..pages {
                    hosts.push(open_host(&browser, &mut pump, w, h).await);
                }
                let label = if gpu {
                    "1 browser, GPU"
                } else {
                    "1 browser, SwiftShader"
                };
                let mem = || chrome_memory().saturating_sub(before) as f64 / 1_048_576.0;
                let hosts = measure(label, name, hosts, (w, h, frames), &mem).await;
                drop(hosts);
                browser.close().await;
            }
        }
    }
    if quick {
        return;
    }
    for (w, h, name, frames) in SIZES {
        for browsers in [2usize, 4] {
            let mut all = Vec::new();
            let mut hosts = Vec::new();
            let before = chrome_memory();
            for _ in 0..browsers {
                let mut pump = listen().await;
                let browser = SceneBrowser::launch_with_allow(true, vec![pump.addr])
                    .await
                    .unwrap();
                hosts.push(open_host(&browser, &mut pump, w, h).await);
                all.push((browser, pump));
            }
            let label = format!("{browsers} browsers x 1 page, GPU");
            let mem = || chrome_memory().saturating_sub(before) as f64 / 1_048_576.0;
            let hosts = measure(&label, name, hosts, (w, h, frames), &mem).await;
            drop(hosts);
            for (b, _) in all {
                b.close().await;
            }
        }
    }
}

async fn next_binary(ws: &mut Ws) -> Bytes {
    loop {
        match ws.next().await {
            Some(Ok(Message::Binary(b))) => return b,
            Some(Ok(Message::Text(t))) => panic!("page error: {t}"),
            Some(Ok(_)) => {}
            other => panic!("socket closed: {other:?}"),
        }
    }
}

/// Which direction limits the rate: frames in only (the page answers 4 bytes), frames out only (the page sends its
/// last result when asked), and both, one page on the GPU.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "probe: run by hand"]
async fn probe_direction() {
    println!("| size | in only fps (MB/s) | out only fps (MB/s) | both fps |");
    println!("|---|---|---|---|");
    for (w, h, name, frames) in SIZES {
        let mut pump = listen().await;
        let browser = SceneBrowser::launch_with_allow(true, vec![pump.addr])
            .await
            .unwrap();
        let mut host = open_host(&browser, &mut pump, w, h).await;
        let px = Bytes::from(noise(3, w, h));
        let mb = (w * h * 4) as f64 / 1_048_576.0;
        for f in 0..3 {
            round(&mut host.ws, f, px.clone()).await;
        }
        host.ws
            .send(Message::text(r#"{"small":true}"#))
            .await
            .unwrap();
        let t = Instant::now();
        for f in 0..frames {
            assert_eq!(round(&mut host.ws, f, px.clone()).await.len(), 4);
        }
        let fin = frames as f64 / t.elapsed().as_secs_f64();
        host.ws
            .send(Message::text(r#"{"small":false}"#))
            .await
            .unwrap();
        let t = Instant::now();
        for _ in 0..frames {
            host.ws.send(Message::text(r#"{"pull":1}"#)).await.unwrap();
            next_binary(&mut host.ws).await;
        }
        let fout = frames as f64 / t.elapsed().as_secs_f64();
        let t = Instant::now();
        for f in 0..frames {
            round(&mut host.ws, f, px.clone()).await;
        }
        let both = frames as f64 / t.elapsed().as_secs_f64();
        println!(
            "| {name} | {fin:.1} ({:.0}) | {fout:.1} ({:.0}) | {both:.1} |",
            fin * mb,
            fout * mb
        );
        browser.close().await;
    }
}
