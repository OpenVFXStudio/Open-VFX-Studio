//! Port of `packages/core/test/scenePage.test.ts` (C2: the studio preview's scene page must mount .tsx scenes by
//! itself). The TS test mounts the page in jsdom; here the page is loaded from the core into headless Chrome (the
//! bundled shell), with the core's real CSP, and driven over CDP.
use crate::common;

use std::process::Stdio;
use std::time::Duration;

use chromiumoxide::Browser;
use chromiumoxide::Page;
use common::*;
use futures::StreamExt;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

const SCENE: &str = "import { useFrame, useScene } from '@ovs/scene'
export default function Scene({ label = 'f' }: { label?: string }) {
  const frame = useFrame()
  const s = useScene()
  return <div id=\"out\">{label}:{frame}:{s.fps}:{s.width}x{s.height}:{s.durationInFrames}</div>
}
";

struct Chrome {
    browser: Browser,
    _child: tokio::process::Child,
    _handler: tokio::task::JoinHandle<()>,
    _profile: Tmp,
}

async fn chrome() -> Chrome {
    let exe = ovs_render::scene::chrome_path().expect("chrome (run pnpm fetch:chrome)");
    let profile = Tmp::new("ovs-chrome-test-");
    let mut child = Command::new(exe)
        .args([
            "--headless",
            "--remote-debugging-port=0",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
        ])
        .arg(format!("--user-data-dir={}", profile.path().display()))
        .arg("about:blank")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let ws = tokio::time::timeout(Duration::from_secs(30), async {
        while let Ok(Some(l)) = lines.next_line().await {
            if let Some(i) = l.find("ws://") {
                return l[i..].trim().to_string();
            }
        }
        panic!("chrome exited");
    })
    .await
    .expect("chrome start");
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    let (browser, mut handler) = Browser::connect(ws).await.unwrap();
    let handler = tokio::spawn(async move { while handler.next().await.is_some() {} });
    Chrome {
        browser,
        _child: child,
        _handler: handler,
        _profile: profile,
    }
}

/// Creates a 25 fps 640x360 project with scenes/x.tsx; returns the core.
async fn core_with_scene() -> Core {
    let core = Core::boot().await;
    let dir = core.tmp.path().join("내 프로젝트");
    let opts = ovs_project::CreateProjectOpts {
        fps: Some(25.0),
        width: Some(640),
        height: Some(360),
    };
    core.handle()
        .service()
        .create(&dir, "p", opts)
        .await
        .unwrap();
    std::fs::write(dir.join("scenes").join("x.tsx"), SCENE).unwrap();
    core
}

async fn scene_page(core: &Core, query: &str) -> String {
    let url = format!(
        "/media/scene-page?src=scenes/x.tsx{query}&mt={}",
        core.media_token
    );
    let r = core.raw("GET", &url, &[], None).await;
    assert_eq!(r.status, 200, "{}", r.text());
    // C2 minor: the page is served with a sandbox CSP so a top-level open cannot use the core's origin.
    assert!(
        r.header("content-security-policy")
            .unwrap()
            .contains("sandbox allow-scripts")
    );
    format!("http://127.0.0.1:{}{url}", core.port)
}

async fn text(page: &Page) -> String {
    page.evaluate("(async () => { await window.__ovs.ready; return document.getElementById('out').textContent })()")
        .await
        .unwrap()
        .into_value::<String>()
        .unwrap()
}

async fn run(page: &Page, js: &str) {
    page.evaluate(format!("(async () => {{ {js}; return true }})()"))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn mounts_a_tsx_scene_with_the_project_fps_size_the_item_duration_and_props_from_the_query_seek_works()
 {
    let core = core_with_scene().await;
    let props = enc(&json!({ "label": "hi" }).to_string());
    let url = scene_page(&core, &format!("&duration=75&props={props}")).await;
    let c = chrome().await;
    let page = c.browser.new_page(url.as_str()).await.unwrap();
    assert_eq!(text(&page).await, "hi:0:25:640x360:75");
    run(&page, "await window.__ovs.seek(12)").await;
    assert_eq!(text(&page).await, "hi:12:25:640x360:75");
    run(&page, "await window.__ovs.setProps({ label: 'yo' })").await;
    assert_eq!(text(&page).await, "yo:12:25:640x360:75");
}

#[tokio::test(flavor = "multi_thread")]
async fn mounts_with_defaults_when_no_duration_props_are_given() {
    let core = core_with_scene().await;
    let url = scene_page(&core, "").await;
    let c = chrome().await;
    let page = c.browser.new_page(url.as_str()).await.unwrap();
    run(
        &page,
        "await window.__ovs.ready; await window.__ovs.seek(3)",
    )
    .await;
    assert_eq!(text(&page).await, "f:3:25:640x360:1");
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_props_that_are_not_a_json_object() {
    let core = core_with_scene().await;
    let r = core
        .raw(
            "GET",
            &format!(
                "/media/scene-page?src=scenes/x.tsx&props=%5B1%5D&mt={}",
                core.media_token
            ),
            &[],
            None,
        )
        .await;
    assert_eq!(r.status, 400);
    assert_eq!(r.json()["error"]["code"], "Invalid");
}

/// Motion graphics 2 (preview parity): the preview opens a scene at its own path, with the media token in the path,
/// so a folder scene's relative URLs (style.css, main.js) resolve inside its folder and carry the token too.
#[tokio::test(flavor = "multi_thread")]
async fn a_scene_opens_at_its_own_path_so_relative_files_load() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let folder = dir.join("scenes").join("내 티커");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("index.html"),
        "<!doctype html><html><head><link rel=\"stylesheet\" href=\"style.css\"></head><body>t</body></html>",
    )
    .unwrap();
    std::fs::write(folder.join("style.css"), "body { color: red }").unwrap();
    let mt = core.media_token.clone();
    let base = format!("/media/__ovs__/{mt}/scenes/%EB%82%B4%20%ED%8B%B0%EC%BB%A4");
    // The folder without its slash goes to the folder with it, so "style.css" resolves inside.
    let r = core
        .raw("GET", &format!("{base}?scene=1&duration=30"), &[], None)
        .await;
    assert_eq!(r.status, 308, "{}", r.text());
    assert_eq!(
        r.header("location").unwrap(),
        format!("{base}/?scene=1&duration=30")
    );
    let page = core
        .raw("GET", &format!("{base}/?scene=1&duration=30"), &[], None)
        .await;
    assert_eq!(page.status, 200, "{}", page.text());
    let body = opened_page(&page.text());
    assert!(
        body.contains("ovs.onFrame") || body.contains("forwardOnly"),
        "the HTML runtime"
    );
    assert!(body.contains("type=\"importmap\""));
    // The bridge tells the studio when the page seeks only forward (it then reopens the page to go back).
    assert!(body.contains("forwardOnly:!!(window.__ovs&&window.__ovs.forwardOnly)"));
    assert!(
        body.contains(&format!("?mt={mt}")),
        "assets carry the token"
    );
    let csp = page.header("content-security-policy").unwrap();
    assert!(
        csp.contains("sandbox allow-scripts") && csp.contains("https:"),
        "{csp}"
    );
    let css = core
        .raw("GET", &format!("{base}/style.css"), &[], None)
        .await;
    assert_eq!(css.status, 200);
    assert!(css.header("content-type").unwrap().starts_with("text/css"));
    assert_eq!(css.header("access-control-allow-origin").unwrap(), "*");
    // The project's raw html through this route is not a scene page: the strict CSP.
    let raw = core
        .raw("GET", &format!("{base}/index.html"), &[], None)
        .await;
    assert!(
        !raw.header("content-security-policy")
            .unwrap()
            .contains("https:")
    );
    // A wrong token, and a path out of the project.
    let bad = core
        .raw("GET", "/media/__ovs__/wrong/scenes/x/style.css", &[], None)
        .await;
    assert_eq!(bad.status, 401);
    let out = core
        .raw(
            "GET",
            &format!("/media/__ovs__/{mt}/..%2F..%2Fsecret.txt"),
            &[],
            None,
        )
        .await;
    assert!(out.status == 403 || out.status == 404, "{}", out.status);
}

/// The preview's pages have an opaque origin, a render's have not: there a page may keep things in the browser's storage
/// and read back the project's pictures it draws. What a page does in the render it does in the preview too.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_has_storage_and_may_read_its_pictures_as_in_a_render() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let of = |b64: &str| {
        base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64).unwrap()
    };
    // One red pixel, and a red VP9 film (this Chrome plays no H.264).
    let red = of(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==",
    );
    let film = of(
        "GkXfo59ChoEBQveBAULygQRC84EIQoKEd2VibUKHgQJChYECGFOAZwEAAAAAAAHMEU2bdLpNu4tTq4QVSalmU6yBoU27i1OrhBZUrmtTrIHGTbuMU6uEElTDZ1OsggETTbuMU6uEHFO7a1OsggG27AEAAAAAAABZAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAVSalmoCrXsYMPQkBNgIRMYXZmV0GETGF2ZkSJiEB5AAAAAAAAFlSua8iuAQAAAAAAAD/XgQFzxYgAAAAAAAAAAZyBACK1nIN1bmSIgQCGhVZfVlA5g4EBI+ODhAvrwgDgkLCBELqBEJqBAlWwhFW5gQESVMNn1HNz0WPAi2PFiAAAAAAAAAABZ8icRaOHRU5DT0RFUkSHj0xhdmMgbGlidnB4LXZwOWfIoUWjiERVUkFUSU9ORIeTMDA6MDA6MDAuNDAwMDAwMDAwAB9DtnXF54EAo6uBAACAgkmDQgAA8AD2ADgkHBhKAAAwYAAAEL//9x2v////X9/////yKsAAo5OBAMgAhgBAkpwAUAAAAyAAAEJAHFO7a5G7j7OBALeK94EB8YIBbPCBAw==",
    );
    let body = "<img id=\"markup\" src=\"red.png\"><video id=\"film\" src=\"red.webm\" muted></video><script>
        sessionStorage.setItem('a', 1); localStorage.b = 'two'
        window.kept = [sessionStorage.getItem('a'), sessionStorage.getItem('none'), sessionStorage.length, localStorage.b,
          localStorage.getItem('b'), Object.keys(localStorage).join(), localStorage.key(0)]
        localStorage.removeItem('b'); sessionStorage.clear()
        window.kept.push(localStorage.length + sessionStorage.length)
        </script></body></html>";
    std::fs::create_dir_all(dir.join("scenes/own")).unwrap();
    std::fs::create_dir_all(dir.join("effects/own")).unwrap();
    std::fs::write(
        dir.join("scenes/own/index.html"),
        format!("<!doctype html><html><head></head><body>{body}"),
    )
    .unwrap();
    std::fs::write(
        dir.join("effects/own/index.html"),
        format!("<!-- ovs-effect: {{\"title\":\"T\",\"about\":\"a\",\"settings\":[]}} --><!doctype html><html><head></head><body>{body}"),
    )
    .unwrap();
    for at in ["scenes/own/red.png", "effects/own/red.png", "media/red.png"] {
        std::fs::create_dir_all(dir.join(at).parent().unwrap()).unwrap();
        std::fs::write(dir.join(at), &red).unwrap();
        std::fs::write(dir.join(at).with_file_name("red.webm"), &film).unwrap();
    }
    let own = format!("http://127.0.0.1:{}", core.port);
    let c = chrome().await;
    for page in ["scenes/own/?scene=1&duration=30", "effects/own/?effect=1"] {
        let url = format!("{own}/media/__ovs__/{}/{page}", core.media_token);
        let page = c.browser.new_page(url.as_str()).await.unwrap();
        let js = "(async () => {
          await window.__ovsOpened
          await window.__ovs?.ready
          const read = async (img) => {
            if (!img.complete || !img.naturalWidth) await new Promise((r) => { img.onload = r; img.onerror = r })
            const g = document.createElement('canvas').getContext('2d')
            g.drawImage(img, 0, 0)
            try { return [...g.getImageData(0, 0, 1, 1).data].join() } catch (e) { return e.name }
          }
          const film = async (v) => {
            if (v.readyState < 2) await new Promise((r) => { v.onloadeddata = r; v.onerror = r })
            const g = document.createElement('canvas').getContext('2d')
            g.drawImage(v, 0, 0)
            try { return v.videoWidth > 0 && g.getImageData(0, 0, 1, 1).data.length } catch (e) { return e.name }
          }
          const another = Object.assign(document.createElement('video'), { muted: true, preload: 'auto', src: 'red.webm' })
          const made = (f) => { const i = new Image(); f(i); return i }
          const elsewhere = made((i) => { i.src = 'https://example.invalid/a.png' })
          return JSON.stringify({
            kept: window.kept,
            markup: await read(document.getElementById('markup')),
            src: await read(made((i) => { i.src = 'red.png' })),
            attribute: await read(made((i) => i.setAttribute('src', 'red.png'))),
            asset: await read(made((i) => { i.src = ovs.asset('media/red.png') })),
            data: await read(made((i) => { i.src = 'data:image/svg+xml,<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"/>' })),
            elsewhere: elsewhere.crossOrigin,
            films: [await film(document.getElementById('film')), await film(another)],
          })
        })()";
        let got = page.evaluate(js).await.unwrap();
        let got: serde_json::Value =
            serde_json::from_str(&got.into_value::<String>().unwrap()).unwrap();
        let red = "255,0,0,255";
        assert_eq!(
            got,
            json!({
                "kept": ["1", null, 1, "two", "two", "b", "b", 0],
                "markup": red, "src": red, "attribute": red, "asset": red,
                "data": "0,0,0,0",
                // Another site's picture is asked for as before: it may refuse to be read.
                "elsewhere": null,
                "films": [4, 4],
            }),
            "{url}"
        );
    }
}

/// What goes wrong in a scene's page is told to the studio, with the script's name and never its address (it holds the
/// media token).
#[tokio::test(flavor = "multi_thread")]
async fn a_scenes_page_tells_what_went_wrong_in_it() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    std::fs::create_dir_all(dir.join("scenes/bad")).unwrap();
    std::fs::write(
        dir.join("scenes/bad/index.html"),
        "<!doctype html><html><head><script>window.told = []
        addEventListener('message', (e) => { if (e.data.type === 'ovs:trouble') told.push(e.data.error + ' stops:' + !!e.data.stops) })
        </script></head><body><script>nowhere.at.all</script><script>Promise.reject(new Error('refused'))</script>
        <script>document.cookie</script><script type='module'>import './gone.js'</script></body></html>",
    )
    .unwrap();
    let url = format!(
        "http://127.0.0.1:{}/media/__ovs__/{}/scenes/bad/?scene=1&duration=30",
        core.port, core.media_token
    );
    let c = chrome().await;
    let page = c.browser.new_page(url.as_str()).await.unwrap();
    let js = "(async () => { for (let i = 0; i < 5000 && told.length < 4; i++) { const c = new MessageChannel(); await new Promise((r) => { c.port1.onmessage = r; c.port2.postMessage(0) }) } return told.join('|') })()";
    let told = page.evaluate(js).await.unwrap().into_value::<String>();
    let told = told.unwrap();
    assert!(told.contains("nowhere is not defined"), "{told}");
    assert!(told.contains("Error: refused stops:true"), "{told}");
    // A script it asks for that is not there: the page says nothing by itself.
    assert!(told.contains("Could not load"), "{told}");
    let of = |part: &str| {
        told.split('|')
            .find(|t| t.contains(part))
            .unwrap_or("")
            .to_string()
    };
    assert!(of("nowhere").ends_with("stops:true"), "{told}");
    assert!(of("Could not load").ends_with("stops:true"), "{told}");
    // Refused only by the preview's page: an export goes well with it.
    assert!(of("SecurityError").ends_with("stops:false"), "{told}");
    assert!(!told.contains(&core.media_token), "{told}");
}

// ---- effect pages and their host in the preview (stage 3 Task 11) ----------------------------------------------

const EFFECT_PAGE: &str = "<!-- ovs-effect: {\"title\":\"Glow <head> test\",\"about\":\"draws <html> glow\",\"settings\":[]} -->\n\
<!doctype html>\n<html><head><title>glow</title></head><body><script>\n\
ovs.onFrame(() => { const c = ovs.output.getContext('2d'); c.clearRect(0, 0, ovs.output.width, ovs.output.height); if (ovs.input) c.drawImage(ovs.input, 0, 0) })\n\
</script></body></html>\n";

/// A 25 fps 640x360 project with `effects/glow.html`, the folder effect `effects/내 글로우/` and a non-effect page
/// `scenes/plain.html`; returns the core and the project folder.
async fn core_with_effects() -> (Core, std::path::PathBuf) {
    let core = core_with_scene().await;
    let dir = core.tmp.path().join("내 프로젝트");
    let fx = dir.join("effects");
    std::fs::create_dir_all(fx.join("내 글로우")).unwrap();
    std::fs::write(fx.join("glow.html"), EFFECT_PAGE).unwrap();
    std::fs::write(fx.join("내 글로우").join("index.html"), EFFECT_PAGE).unwrap();
    std::fs::write(fx.join("내 글로우").join("style.css"), "body { margin: 0 }").unwrap();
    std::fs::write(
        dir.join("scenes").join("plain.html"),
        "<!doctype html><html><head></head><body>hi</body></html>",
    )
    .unwrap();
    (core, dir)
}

/// The effect page as served: 200, its head starts with the config, then the effect runtime (by URL, with the
/// token), then the libraries' import map, before anything of the page's own; the header stays its first line.
fn assert_effect_page(r: &Resp, own: &str, mt: &str) {
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.header("content-type").unwrap().starts_with("text/html"));
    let body = r.text();
    assert!(
        body.starts_with("<!-- ovs-effect: {\"title\":\"Glow <head> test\""),
        "{body}"
    );
    let header_end = body.find("-->").unwrap();
    let config = body.find("__OVS_CONFIG__").unwrap();
    let runtime = body
        .find(&format!(
            "<script src=\"{own}/media/effect-libs/effect-runtime.js?mt={mt}\"></script>"
        ))
        .expect("the effect runtime by URL");
    let map = body.find("type=\"importmap\"").unwrap();
    let title = body.find("<title>").unwrap();
    assert!(
        header_end < config && config < runtime && runtime < map && map < title,
        "{body}"
    );
    // The project frame before the runtime makes ovs.output; assets resolve under /media/ with the token.
    assert!(
        body.contains("\"width\":640")
            && body.contains("\"height\":360")
            && body.contains("\"fps\":25"),
        "{body}"
    );
    assert!(
        body.contains(&format!("__OVS_ASSET_BASE__=\"{own}/media/\"")),
        "{body}"
    );
    assert!(
        body.contains(&format!("__OVS_ASSET_QUERY__=\"?mt={mt}\"")),
        "{body}"
    );
    assert!(
        body.contains(&format!("{own}/media/scene-libs/three.js?mt={mt}")),
        "{body}"
    );
    // Only the effect runtime: never the scene runtime nor the scene page's seek bridge.
    assert!(
        !body.contains("ovs:seek") && !body.contains("forwardOnly"),
        "{body}"
    );
    assert!(!body.contains("scene-html-runtime"), "{body}");
    // The scene page's CSP: sandboxed, the internet over https/wss, no frames.
    let csp = r.header("content-security-policy").unwrap();
    assert_eq!(
        csp,
        format!(
            "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' {own}/media/ https:; style-src 'unsafe-inline' {own}/media/ https:; img-src {own}/media/ data: blob: https:; media-src {own}/media/ data: blob: https:; font-src {own}/media/ data: https:; connect-src {own}/media/ https: wss:; form-action 'none'; base-uri 'none'"
        )
    );
    assert_eq!(r.header("access-control-allow-origin").unwrap(), "*");
    assert_eq!(r.header("x-content-type-options").unwrap(), "nosniff");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_effect_page_gets_the_effect_runtime_first_and_the_scene_csp() {
    let (core, _dir) = core_with_effects().await;
    let mt = core.media_token.clone();
    let own = format!("http://127.0.0.1:{}", core.port);
    let r = core
        .raw(
            "GET",
            &format!("/media/__ovs__/{mt}/effects/glow.html?effect=1"),
            &[],
            None,
        )
        .await;
    assert_effect_page(&r, &own, &mt);
    // A folder effect: without its slash it goes to the folder with it, so its relative files resolve inside.
    let base = format!("/media/__ovs__/{mt}/effects/%EB%82%B4%20%EA%B8%80%EB%A1%9C%EC%9A%B0");
    let r = core
        .raw("GET", &format!("{base}?effect=1"), &[], None)
        .await;
    assert_eq!(r.status, 308, "{}", r.text());
    assert_eq!(r.header("location").unwrap(), format!("{base}/?effect=1"));
    let r = core
        .raw("GET", &format!("{base}/?effect=1"), &[], None)
        .await;
    assert_effect_page(&r, &own, &mt);
    let css = core
        .raw("GET", &format!("{base}/style.css"), &[], None)
        .await;
    assert_eq!(css.status, 200);
    assert_eq!(css.header("access-control-allow-origin").unwrap(), "*");
    // The page's raw file through this route is not an effect page: the strict CSP, no runtime.
    let raw = core
        .raw(
            "GET",
            &format!("/media/__ovs__/{mt}/effects/glow.html"),
            &[],
            None,
        )
        .await;
    assert_eq!(raw.status, 200);
    assert!(!raw.text().contains("effect-runtime.js"));
    let csp = raw.header("content-security-policy").unwrap();
    assert!(
        !csp.contains("https:") && !csp.contains("frame-src"),
        "{csp}"
    );
    // Scene pages keep their CSP: no frames.
    let scene = core
        .raw(
            "GET",
            &format!("/media/__ovs__/{mt}/scenes/plain.html?scene=1"),
            &[],
            None,
        )
        .await;
    assert_eq!(scene.status, 200, "{}", scene.text());
    assert!(
        !scene
            .header("content-security-policy")
            .unwrap()
            .contains("frame-src")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn korean_effect_path_serves_with_runtime() {
    let (core, dir) = core_with_effects().await;
    std::fs::write(dir.join("effects").join("글리치 효과.html"), EFFECT_PAGE).unwrap();
    let mt = core.media_token.clone();
    let own = format!("http://127.0.0.1:{}", core.port);
    let path = format!(
        "/media/__ovs__/{mt}/effects/{}?effect=1",
        enc("글리치 효과.html")
    );
    let r = core.raw("GET", &path, &[], None).await;
    assert_effect_page(&r, &own, &mt);
}

#[tokio::test(flavor = "multi_thread")]
async fn effect_pages_refuse_what_is_not_an_effect_page() {
    let (core, dir) = core_with_effects().await;
    let mt = core.media_token.clone();
    std::fs::write(core.tmp.path().join("secret.html"), EFFECT_PAGE).unwrap();
    std::fs::write(dir.join("secret.html"), EFFECT_PAGE).unwrap();
    let get = |p: String| {
        let core = &core;
        async move { core.raw("GET", &p, &[], None).await }
    };
    // A wrong token.
    let r = get("/media/__ovs__/wrong/effects/glow.html?effect=1".into()).await;
    assert_eq!(r.status, 401);
    // Out of the project, and out of effects/.
    for rest in [
        "..%2F..%2Fsecret.html",
        "effects%2F..%2F..%2Fsecret.html",
        "effects/..%2Fsecret.html",
        "effects%2F..%2Fsecret.html",
        "secret.html",
        "scenes/plain.html",
        "effects/%EB%82%B4%20%EA%B8%80%EB%A1%9C%EC%9A%B0/style.css",
        "effects/%EB%82%B4%20%EA%B8%80%EB%A1%9C%EC%9A%B0/index.html",
        "effects/missing.html",
        "effects/missing",
        "effects",
        "effects/",
    ] {
        let r = get(format!("/media/__ovs__/{mt}/{rest}?effect=1")).await;
        assert_eq!(r.status, 404, "{rest}: {}", r.text());
        assert!(!r.text().contains("effect-runtime.js"), "{rest}");
    }
    // Not a scene page and an effect page at once.
    let r = get(format!(
        "/media/__ovs__/{mt}/effects/glow.html?effect=1&scene=1"
    ))
    .await;
    assert_eq!(r.status, 400, "{}", r.text());
    // An effect page reached through a link is not served (the catalog never follows one).
    #[cfg(windows)]
    {
        let outside = Tmp::new("ovs-outside-fx-");
        std::fs::write(outside.path().join("x.html"), EFFECT_PAGE).unwrap();
        let link = dir.join("effects").join("linked");
        let ok = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(outside.path())
            .output()
            .is_ok_and(|o| o.status.success());
        if ok {
            let r = get(format!("/media/__ovs__/{mt}/effects/linked/?effect=1")).await;
            assert_eq!(r.status, 404, "{}", r.text());
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_effect_host_page_frames_only_effect_pages() {
    let (core, _dir) = core_with_effects().await;
    let mt = core.media_token.clone();
    let own = format!("http://127.0.0.1:{}", core.port);
    let r = core
        .raw("GET", &format!("/media/effect-host?mt={mt}"), &[], None)
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.header("content-type").unwrap().starts_with("text/html"));
    let body = r.text();
    assert!(body.starts_with("<!doctype html>"), "{body}");
    assert!(
        body.contains(&format!(
            "<script src=\"{own}/media/effect-libs/effect-host.js?mt={mt}\"></script>"
        )),
        "{body}"
    );
    // The host frames effect pages (/media/__ovs__/…) and reads the clip's proxy (/media/), nothing on the internet.
    assert_eq!(
        r.header("content-security-policy").unwrap(),
        format!(
            "sandbox allow-scripts; default-src 'none'; script-src 'unsafe-inline' {own}/media/; style-src 'unsafe-inline' {own}/media/; img-src {own}/media/ data: blob:; media-src {own}/media/ data: blob:; font-src {own}/media/ data:; connect-src {own}/media/; frame-src {own}/media/__ovs__/; form-action 'none'; base-uri 'none'"
        )
    );
    assert_eq!(r.header("access-control-allow-origin").unwrap(), "*");
    // The token is needed.
    assert_eq!(
        core.raw("GET", "/media/effect-host", &[], None)
            .await
            .status,
        401
    );
    assert_eq!(
        core.raw("GET", "/media/effect-host?mt=wrong", &[], None)
            .await
            .status,
        401
    );
    // OVS's two effect scripts, and nothing else by that route.
    for file in ["effect-host.js", "effect-runtime.js"] {
        let js = core
            .raw(
                "GET",
                &format!("/media/effect-libs/{file}?mt={mt}"),
                &[],
                None,
            )
            .await;
        assert_eq!(js.status, 200, "{file}: {}", js.text());
        assert!(
            js.header("content-type")
                .unwrap()
                .starts_with("text/javascript")
        );
        assert_eq!(js.header("access-control-allow-origin").unwrap(), "*");
        assert!(js.header("content-security-policy").is_none());
        assert!(js.text().len() > 1000, "{file}");
    }
    for file in [
        "scene-runtime.js",
        "scene-html-runtime.js",
        "..%2Fscene-runtime.js",
        "effect-host.ts",
        "x",
    ] {
        let r = core
            .raw(
                "GET",
                &format!("/media/effect-libs/{file}?mt={mt}"),
                &[],
                None,
            )
            .await;
        assert_eq!(r.status, 404, "{file}");
    }
    assert_eq!(
        core.raw("GET", "/media/effect-libs/effect-host.js", &[], None)
            .await
            .status,
        401
    );
}

/// Regression: the route that serves files from anywhere on disk stays closed to an opaque origin (the effect host and
/// its pages are sandboxed: their Origin is `null`).
#[tokio::test(flavor = "multi_thread")]
async fn media_asset_still_refuses_an_opaque_origin() {
    let (core, dir) = core_with_effects().await;
    std::fs::create_dir_all(dir.join("media")).unwrap();
    std::fs::write(dir.join("media").join("a.mp4"), "BYTES").unwrap();
    let r = core
        .post(
            "/api/ops",
            json!({ "actor": human(), "ops": [{ "op": "addAsset", "asset": asset_json() }] }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    let url = format!("/media/asset/av?mt={}", core.media_token);
    assert_eq!(core.raw("GET", &url, &[], None).await.status, 200);
    let r = core.raw("GET", &url, &[("origin", "null")], None).await;
    assert_eq!(r.status, 403);
    assert!(r.header("access-control-allow-origin").is_none());
}

/// In Chrome, with the core's real CSP: the host page loads its script, frames a project effect page (frame-src), the
/// page loads the effect runtime and answers, and the host says it is ready to the studio (here: the page itself).
#[tokio::test(flavor = "multi_thread")]
async fn the_effect_host_runs_a_project_effect_page_in_chrome() {
    let (core, _dir) = core_with_effects().await;
    let mt = core.media_token.clone();
    let own = format!("http://127.0.0.1:{}", core.port);
    let c = chrome().await;
    let page = c
        .browser
        .new_page(format!("{own}/media/effect-host?mt={mt}").as_str())
        .await
        .unwrap();
    let effect = format!(
        "{own}/media/__ovs__/{mt}/effects/{}/?effect=1",
        enc("내 글로우")
    );
    let js = format!(
        "(async () => {{
          const got = new Promise((res) => {{
            addEventListener('message', (e) => {{
              const d = e.data
              if (d && (d.type === 'ovs:host-ready' || (d.type === 'ovs:host-error' && d.effect !== null))) res(JSON.stringify(d))
            }})
            setTimeout(() => res('timeout'), 20000)
          }})
          postMessage({{ type: 'ovs:host-init', config: {{ w: 64, h: 36, fps: 25, input: 'bitmap', holdTimeoutMs: 5000,
            effects: [{{ url: {url}, specs: [] }}] }} }}, '*')
          return await got
        }})()",
        url = serde_json::to_string(&effect).unwrap()
    );
    let got = page
        .evaluate(js)
        .await
        .unwrap()
        .into_value::<String>()
        .unwrap();
    // The host says which form each page took (a free-form page here: it draws, no ovs.shader).
    assert_eq!(got, "{\"type\":\"ovs:host-ready\",\"forms\":[\"free\"]}");
}

/// The preview puts each set of effect pages on a site of its own (`http://fx<hash>.localhost:<port>`), so Chromium
/// gives it a renderer process of its own and a page that never yields freezes only its own hosts. The core serves its
/// /media/ routes there exactly as on 127.0.0.1 (the host page, its scripts, the effect pages and project files, each
/// with the media token, the CSP naming that origin), and nothing else: the API and the studio answer 421 there, as
/// does any other name under localhost or another port.
#[tokio::test(flavor = "multi_thread")]
async fn effect_hosts_are_served_on_a_localhost_site_of_their_own() {
    let (core, _dir) = core_with_effects().await;
    let mt = core.media_token.clone();
    let site = format!("fx3k9a.localhost:{}", core.port);
    let own = format!("http://{site}");
    let at = |path: String| {
        let (core, site) = (&core, site.clone());
        async move { core.raw("GET", &path, &[("host", &site)], None).await }
    };
    let r = at(format!("/media/effect-host?mt={mt}")).await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.text().contains(&format!(
        "<script src=\"{own}/media/effect-libs/effect-host.js?mt={mt}\"></script>"
    )));
    let csp = r.header("content-security-policy").unwrap();
    assert!(
        csp.starts_with("sandbox allow-scripts; default-src 'none';"),
        "{csp}"
    );
    assert!(
        csp.contains(&format!("frame-src {own}/media/__ovs__/;")),
        "{csp}"
    );
    assert!(
        csp.contains(&format!("media-src {own}/media/ data: blob:;")),
        "{csp}"
    );
    assert!(!csp.contains("127.0.0.1"), "{csp}");
    // Its scripts, and an effect page with the runtime from the same site.
    let js = at(format!("/media/effect-libs/effect-host.js?mt={mt}")).await;
    assert_eq!(js.status, 200);
    let page = at(format!("/media/__ovs__/{mt}/effects/glow.html?effect=1")).await;
    assert_effect_page(&page, &own, &mt);
    // Still the media token, as on 127.0.0.1.
    assert_eq!(at("/media/effect-host".into()).await.status, 401);
    assert_eq!(at("/media/effect-host?mt=wrong".into()).await.status, 401);
    // Only /media/ (canonical: an encoded path is no way round), only one name under localhost, only this port.
    let bearer = format!("Bearer {}", core.token);
    for path in ["/api/health", "/%61pi/health", "/"] {
        let r = core
            .raw(
                "GET",
                path,
                &[("host", &site), ("authorization", &bearer)],
                None,
            )
            .await;
        assert_eq!(r.status, 421, "{path}");
    }
    for host in [
        format!("a.fx3k9a.localhost:{}", core.port),
        format!("fx3k9a.localhost:{}", core.port.wrapping_add(1)),
        format!("fx_3.localhost:{}", core.port),
        format!(".localhost:{}", core.port),
        format!("fx3k9a.localhost.evil.example:{}", core.port),
    ] {
        let r = core
            .raw(
                "GET",
                &format!("/media/effect-host?mt={mt}"),
                &[("host", &host)],
                None,
            )
            .await;
        assert_eq!(r.status, 421, "{host}");
    }
}
