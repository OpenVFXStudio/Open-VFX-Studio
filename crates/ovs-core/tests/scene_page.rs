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
    let body = page.text();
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
