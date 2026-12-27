//! Port of `packages/render/src/scene/browser.ts`: finding Chrome and launching it headless for scene rendering.
//!
//! Lookup order (Global Constraints, P20): env `OVS_CHROME` (set but missing → `MissingTool`, no fallback, like
//! `OVS_FFMPEG`), then the bundled chrome-headless-shell next to the ovs executable
//! (`<exe dir>/chrome-headless-shell/<platform>/chrome-headless-shell[.exe]`), then the dev cache that
//! `pnpm fetch:chrome` fills (`<repo>/.cache/chrome-headless-shell/<platform>/…`, in the workspace holding the executable, never the cwd), then the
//! system Chrome.
//!
//! Launch: we spawn Chrome ourselves (tokio, `kill_on_drop`, `CREATE_NO_WINDOW`, a private profile folder) and attach
//! chromiumoxide to the DevTools URL Chrome prints, so the flags are exactly ours. I4: no file access is enabled
//! (pages come from request interception, see `sandbox.rs`), and every request that interception does not answer
//! (WebSocket, anything else) goes to a dead proxy, loopback included, so a scene cannot reach the network or the
//! local core.
use super::RenderError;
use chromiumoxide::Browser;
use chromiumoxide::Page;
use chromiumoxide::handler::HandlerConfig;
use futures::StreamExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;

const LAUNCH_TIMEOUT: Duration = Duration::from_secs(30);

/// The Chrome for Testing platform name of this machine (`win64`, `mac-arm64`, `mac-x64`, `linux64`), or `None` where
/// no chrome-headless-shell build exists.
pub fn chrome_platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("win64"),
        ("macos", "aarch64") => Some("mac-arm64"),
        ("macos", "x86_64") => Some("mac-x64"),
        ("linux", "x86_64") => Some("linux64"),
        _ => None,
    }
}

fn shell_exe() -> &'static str {
    if cfg!(windows) {
        "chrome-headless-shell.exe"
    } else {
        "chrome-headless-shell"
    }
}

/// System Chrome locations, most likely first. Safari/WebKit is never used.
pub fn system_chrome_paths() -> Vec<PathBuf> {
    let list: &[&str] = if cfg!(windows) {
        &[
            "C:/Program Files/Google/Chrome/Application/chrome.exe",
            "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
        ]
    } else if cfg!(target_os = "macos") {
        &[
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
        ]
    } else {
        &[
            "/usr/bin/google-chrome",
            "/usr/bin/google-chrome-stable",
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
        ]
    };
    list.iter().map(PathBuf::from).collect()
}

fn missing_chrome(hint: &str) -> RenderError {
    RenderError::MissingTool {
        tool: "chrome".into(),
        hint: hint.into(),
    }
}

/// Pure Chrome lookup. `env` is `OVS_CHROME`; `exe_dir` the ovs executable's folder; `roots` the workspace roots whose
/// `.cache` holds the dev copy (`chrome_path` passes the workspace holding the executable, never the cwd; folders above
/// a root are never probed); `exists` the file probe.
pub fn resolve_chrome(
    env: Option<&str>,
    exe_dir: Option<&Path>,
    roots: &[PathBuf],
    exists: &dyn Fn(&Path) -> bool,
) -> Result<PathBuf, RenderError> {
    if let Some(v) = env.filter(|v| !v.is_empty()) {
        let p = PathBuf::from(v);
        return if exists(&p) {
            Ok(p)
        } else {
            Err(missing_chrome(&format!(" at {v} (OVS_CHROME)")))
        };
    }
    if let Some(plat) = chrome_platform() {
        if let Some(d) = exe_dir {
            let shipped = d.join("chrome-headless-shell").join(plat).join(shell_exe());
            if exists(&shipped) {
                return Ok(shipped);
            }
        }
        // Only the roots themselves: never the folders above them (`C:\.cache`, …).
        for dir in roots {
            let cached = dir
                .join(".cache")
                .join("chrome-headless-shell")
                .join(plat)
                .join(shell_exe());
            if exists(&cached) {
                return Ok(cached);
            }
        }
    }
    if let Some(p) = system_chrome_paths().into_iter().find(|p| exists(p)) {
        return Ok(p);
    }
    Err(missing_chrome(
        " (set OVS_CHROME, run `pnpm fetch:chrome` in the OVS workspace, or install Google Chrome)",
    ))
}

/// Chrome for this process (see the module docs). Blocking (file probes): call it from `spawn_blocking`.
pub fn chrome_path() -> Result<PathBuf, RenderError> {
    let env = std::env::var("OVS_CHROME").ok();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf));
    // The dev cache only in the workspace holding the executable; never walked up from the cwd.
    let roots: Vec<PathBuf> = super::dev_workspace_root().into_iter().collect();
    resolve_chrome(env.as_deref(), exe_dir.as_deref(), &roots, &|p| p.is_file())
}

/// Whether scenes render on the GPU: yes, unless env `OVS_SCENE_GPU` is `0` (forces SwiftShader, for troubleshooting).
pub fn scene_gpu() -> bool {
    scene_gpu_from(std::env::var("OVS_SCENE_GPU").ok().as_deref())
}

fn scene_gpu_from(v: Option<&str>) -> bool {
    v.map(str::trim) != Some("0")
}

/// What turns on the GPU for WebGL in headless Chrome (by default it draws WebGL with SwiftShader on the CPU). On a PC
/// without a usable GPU Chrome still falls back to SwiftShader by itself.
///
/// Only WebGL: the rest of the page (text, SVG, CSS, layers with opacity or transforms) is still rasterised and
/// composited on the CPU, which draws a frame the same way every time. On the GPU it did not: an antialiased edge or a
/// fading layer now and then came out one level apart between two renders of the same frame (measured on the scene
/// examples: one pixel, one alpha level), so the same scene rendered twice, or split over several pages, was not the
/// same file. Measured as fast either way. WebGL itself stays on the GPU, where a few pixels can still differ by one
/// level between renders (the GPU's own rounding).
fn gpu_args() -> &'static [&'static str] {
    if cfg!(windows) {
        &[
            "--enable-gpu",
            "--use-angle=d3d11",
            "--disable-gpu-rasterization",
            "--disable-gpu-compositing",
        ]
    } else if cfg!(target_os = "macos") {
        &[
            "--enable-gpu",
            "--use-angle=metal",
            "--disable-gpu-rasterization",
            "--disable-gpu-compositing",
        ]
    } else {
        &[
            "--enable-gpu",
            "--disable-gpu-rasterization",
            "--disable-gpu-compositing",
        ]
    }
}

/// The flags `browser.ts` launches with, plus what a fresh private headless profile needs; with `gpu`, the flags that
/// put WebGL on the GPU. All traffic, loopback included, goes to the scene proxy on `proxy_port` (`net.rs`), which
/// lets through only the public internet.
fn launch_args(profile: &Path, gpu: bool, proxy_port: u16) -> Vec<std::ffi::OsString> {
    let mut a: Vec<std::ffi::OsString> = [
        "--headless",
        "--remote-debugging-port=0",
        "--disable-gpu-sandbox",
        "--hide-scrollbars",
        "--mute-audio",
        "--force-color-profile=srgb",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-extensions",
        "--disable-sync",
        "--disable-default-apps",
        "--disable-component-update",
        "--disable-background-networking",
        "--disable-background-timer-throttling",
        "--disable-backgrounding-occluded-windows",
        "--disable-renderer-backgrounding",
        "--disable-breakpad",
        "--proxy-bypass-list=<-loopback>",
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
    ]
    .iter()
    .map(Into::into)
    .collect();
    a.push(format!("--proxy-server=http://127.0.0.1:{proxy_port}").into());
    if gpu {
        a.extend(gpu_args().iter().map(Into::into));
    }
    let mut p = std::ffi::OsString::from("--user-data-dir=");
    p.push(profile.as_os_str());
    a.push(p);
    a.push("about:blank".into());
    a
}

/// A launched headless Chrome. Dropping it kills Chrome (and removes its private profile folder); `close` does the
/// same gracefully. Shareable across renders (`Arc<SceneBrowser>`), as `renderTimeline.ts` shares one browser.
pub struct SceneBrowser {
    browser: Browser,
    child: Option<Child>,
    handler: JoinHandle<()>,
    stderr: Arc<Mutex<String>>,
    profile: PathBuf,
    /// The scene network rule; stops with the browser.
    _proxy: super::net::NetProxy,
}

/// How long one command to Chrome may take before it fails. Busy drawing effect pages, Chrome opened a page in a median
/// 21 s and up to 68 s (a 16-minute episode, 2026-12-21); chromiumoxide's default of 30 s failed the whole render there.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);

/// The connection's settings: no viewport of its own, no request interception, [`COMMAND_TIMEOUT`].
fn handler_config() -> HandlerConfig {
    HandlerConfig {
        viewport: None,
        request_intercept: false,
        request_timeout: COMMAND_TIMEOUT,
        ..HandlerConfig::default()
    }
}

impl SceneBrowser {
    /// Launches Chrome found by `chrome_path()`, WebGL on the GPU unless `OVS_SCENE_GPU=0`.
    pub async fn launch() -> Result<Self, RenderError> {
        Self::launch_gpu(scene_gpu()).await
    }

    /// Launches Chrome found by `chrome_path()`; `gpu: false` draws WebGL with SwiftShader on the CPU too, so every
    /// frame comes out the same on any PC (for tests that compare renders bit for bit).
    pub async fn launch_gpu(gpu: bool) -> Result<Self, RenderError> {
        let chrome = tokio::task::spawn_blocking(chrome_path)
            .await
            .map_err(|e| RenderError::Browser(format!("chrome lookup failed: {e}")))??;
        Self::launch_on(&chrome, gpu, Vec::new()).await
    }

    /// Launches the given Chrome executable.
    pub async fn launch_with(chrome: &Path) -> Result<Self, RenderError> {
        Self::launch_on(chrome, scene_gpu(), Vec::new()).await
    }

    /// Launches Chrome found by `chrome_path()` (`gpu` as in [`Self::launch_gpu`]) whose scene proxy also lets pages
    /// reach the exact loopback addresses in `allow`, and nothing else local: the effect pump's own WebSocket
    /// listener.
    pub async fn launch_with_allow(
        gpu: bool,
        allow: Vec<std::net::SocketAddr>,
    ) -> Result<Self, RenderError> {
        let chrome = tokio::task::spawn_blocking(chrome_path)
            .await
            .map_err(|e| RenderError::Browser(format!("chrome lookup failed: {e}")))??;
        Self::launch_on(&chrome, gpu, allow).await
    }

    async fn launch_on(
        chrome: &Path,
        gpu: bool,
        allow: Vec<std::net::SocketAddr>,
    ) -> Result<Self, RenderError> {
        let profile = std::env::temp_dir().join(format!(
            "ovs-chrome-{}-{:08x}",
            std::process::id(),
            fastrand::u32(..)
        ));
        tokio::fs::create_dir_all(&profile).await.map_err(|e| {
            RenderError::Browser(format!("cannot create a Chrome profile folder: {e}"))
        })?;
        let opts = super::net::ProxyOptions {
            allow,
            ..Default::default()
        };
        let proxy = match super::net::start_proxy(opts).await {
            Ok(p) => p,
            Err(e) => {
                remove_profile(profile);
                return Err(RenderError::Browser(format!(
                    "cannot start the scene network proxy: {e}"
                )));
            }
        };
        let mut cmd = Command::new(chrome);
        cmd.args(launch_args(&profile, gpu, proxy.port()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(ovs_media::quiet_flags());
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                remove_profile(profile);
                return Err(if e.kind() == std::io::ErrorKind::NotFound {
                    missing_chrome(&format!(" at {}", chrome.display()))
                } else {
                    RenderError::Browser(format!("cannot start {}: {e}", chrome.display()))
                });
            }
        };
        ovs_media::started::note(chrome, child.id());
        let stderr = Arc::new(Mutex::new(String::new()));
        let pipe = child.stderr.take().expect("piped stderr");
        let found = tokio::time::timeout(LAUNCH_TIMEOUT, devtools_url(pipe, stderr.clone())).await;
        let ws = match found {
            Ok(Some((ws, rest))) => {
                // Keep draining stderr so Chrome never blocks on a full pipe; keep a tail for error messages.
                let tail = stderr.clone();
                tokio::spawn(drain(rest, tail));
                ws
            }
            other => {
                let _ = child.kill().await;
                remove_profile(profile);
                let log = tail_of(&stderr);
                return Err(RenderError::Browser(match other {
                    Err(_) => format!("Chrome did not start within {LAUNCH_TIMEOUT:?}: {log}"),
                    _ => format!("Chrome exited during startup: {log}"),
                }));
            }
        };
        let (browser, mut handler) = match Browser::connect_with_config(ws, handler_config()).await
        {
            Ok(b) => b,
            Err(e) => {
                let _ = child.kill().await;
                remove_profile(profile);
                return Err(RenderError::Browser(format!(
                    "cannot attach to Chrome: {e}"
                )));
            }
        };
        let handler = tokio::spawn(async move {
            while let Some(ev) = handler.next().await {
                if ev.is_err() {
                    break;
                }
            }
        });
        Ok(SceneBrowser {
            browser,
            child: Some(child),
            handler,
            stderr,
            profile,
            _proxy: proxy,
        })
    }

    /// A blank page in this browser.
    pub async fn new_page(&self) -> Result<Page, RenderError> {
        self.browser
            .new_page("about:blank")
            .await
            .map_err(|e| self.err(format!("cannot open a page: {e}")))
    }

    /// How many pages Chrome has open (its first blank tab too).
    pub(crate) async fn page_count(&self) -> usize {
        self.browser.pages().await.map_or(0, |p| p.len())
    }

    /// A browser error with the tail of Chrome's log.
    pub(crate) fn err(&self, msg: String) -> RenderError {
        let log = tail_of(&self.stderr);
        RenderError::Browser(if log.is_empty() {
            msg
        } else {
            format!("{msg} (chrome: {log})")
        })
    }

    /// Closes Chrome and waits for it to exit.
    pub async fn close(mut self) {
        let helpers = self.helpers().await;
        let _ = tokio::time::timeout(Duration::from_secs(2), self.browser.close()).await;
        if let Some(mut c) = self.child.take() {
            let exited = tokio::time::timeout(Duration::from_secs(2), c.wait()).await;
            if exited.is_err() {
                let _ = c.kill().await;
            }
        }
        end_helpers(helpers).await;
        self.remove_profile_now().await;
    }

    /// Ends Chrome and its helper processes at once, without asking its pages to close, and waits for them to exit. For a browser whose pages
    /// need no goodbye (the effect rig's): with effect pages open, Chrome answered a graceful close late (in the app,
    /// up to its 2 s + 2 s timeouts, after 5 s and 1.5 s page closes before that).
    pub async fn kill(mut self) {
        let helpers = self.helpers().await;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill().await;
        }
        end_helpers(helpers).await;
        self.remove_profile_now().await;
    }

    /// Chrome's helper processes (GPU, network, the renderers). Ended from outside, Chrome does not end them: each
    /// leaves by itself when it notices, which one busy or still starting may do seconds later, with the profile's files
    /// and its memory held until then.
    async fn helpers(&self) -> Vec<Helper> {
        let Some(root) = self.child.as_ref().and_then(|c| c.id()) else {
            return Vec::new();
        };
        tokio::task::spawn_blocking(move || helpers_of(root))
            .await
            .unwrap_or_default()
    }

    /// Removes the profile here (Chrome's helper processes may hold files for a moment after it exits), so a process
    /// that exits right after `close` or `kill` leaves nothing behind. Drop then only aborts the handler.
    async fn remove_profile_now(&mut self) {
        let profile = std::mem::take(&mut self.profile);
        for _ in 0..50 {
            if tokio::fs::remove_dir_all(&profile).await.is_ok()
                || !tokio::fs::try_exists(&profile).await.unwrap_or(false)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

impl Drop for SceneBrowser {
    fn drop(&mut self) {
        self.handler.abort();
        let mut root = None;
        if let Some(c) = self.child.as_mut() {
            root = c.id();
            let _ = c.start_kill();
        }
        let profile = std::mem::take(&mut self.profile);
        if root.is_none() && profile.as_os_str().is_empty() {
            return;
        }
        in_the_end(move || {
            // Windows keeps the pid of the parent that is gone. Elsewhere they are nobody's by now and leave by themselves.
            if let Some(root) = root {
                end(&helpers_of(root));
            }
            clear_profile(&profile);
        });
    }
}

/// A process: its pid, and when it started (Windows gives a pid to the next process at once).
type Helper = (u32, u64);

/// The processes below `root` that are Chrome's as well: another program could have got the pid of a parent that is
/// gone.
fn helpers_of(root: u32) -> Vec<Helper> {
    let Ok(mut sys) = sysinfo::System::new() else {
        return Vec::new();
    };
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::All,
        true,
        sysinfo::ProcessRefreshKind::nothing(),
    );
    let chrome = |p: &sysinfo::Process| {
        let name = p.name().to_string_lossy().to_ascii_lowercase();
        name.contains("chrom")
    };
    let mut found = vec![sysinfo::Pid::from_u32(root)];
    let mut helpers = Vec::new();
    let mut i = 0;
    while i < found.len() {
        for (pid, p) in sys.processes() {
            if p.parent() == Some(found[i]) && !found.contains(pid) && chrome(p) {
                found.push(*pid);
                helpers.push((pid.as_u32(), p.start_time()));
            }
        }
        i += 1;
    }
    helpers
}

/// Ends those of `helpers` that still run; says how many there were.
fn end(helpers: &[Helper]) -> usize {
    if helpers.is_empty() {
        return 0;
    }
    let Ok(mut sys) = sysinfo::System::new() else {
        return 0;
    };
    let pids: Vec<_> = (helpers.iter())
        .map(|(pid, _)| sysinfo::Pid::from_u32(*pid))
        .collect();
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::Some(&pids),
        true,
        sysinfo::ProcessRefreshKind::nothing(),
    );
    let same = |(pid, started): &&Helper| {
        let p = sys.process(sysinfo::Pid::from_u32(*pid));
        p.is_some_and(|p| p.start_time() == *started)
    };
    let left: Vec<_> = helpers.iter().filter(same).collect();
    for (pid, _) in &left {
        if let Some(p) = sys.process(sysinfo::Pid::from_u32(*pid)) {
            p.kill();
        }
    }
    left.len()
}

/// Ends `helpers` and waits until they are gone, 5 s at most.
async fn end_helpers(helpers: Vec<Helper>) {
    let _ = tokio::task::spawn_blocking(move || {
        for _ in 0..100 {
            if end(&helpers) == 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    })
    .await;
}

/// Removes a Chrome profile folder off-thread, retrying while the just-killed browser releases its files.
fn remove_profile(p: PathBuf) {
    in_the_end(move || clear_profile(&p));
}

/// What still ends browsers and removes their profiles.
static ENDING: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());

/// Does `work` on a thread of its own, which [`ended`] waits for.
fn in_the_end(work: impl FnOnce() + Send + 'static) {
    let mut all = ENDING.lock().unwrap_or_else(|p| p.into_inner());
    all.retain(|t| !t.is_finished());
    all.push(std::thread::spawn(work));
}

/// Waits, `limit` at most, until the browsers that were dropped have ended and their profiles are gone. For a process
/// about to exit: its threads end with it, and a profile (tens of megabytes) would stay. Blocking.
pub fn ended(limit: Duration) {
    let until = std::time::Instant::now() + limit;
    while std::time::Instant::now() < until {
        let mut all = ENDING.lock().unwrap_or_else(|p| p.into_inner());
        all.retain(|t| !t.is_finished());
        if all.is_empty() {
            return;
        }
        drop(all);
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn clear_profile(p: &Path) {
    if p.as_os_str().is_empty() {
        return;
    }
    for _ in 0..100 {
        if std::fs::remove_dir_all(p).is_ok() || !p.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Removes what a core that was ended by force left in the temporary folder: its Chrome profiles (tens of megabytes
/// each) and mask pictures. `pid` was that core's. Off-thread.
pub fn clear_left_of(pid: u32) {
    std::thread::spawn(move || clear_left_in(&std::env::temp_dir(), pid));
}

fn clear_left_in(temp: &Path, pid: u32) {
    let ours = [format!("ovs-chrome-{pid}-"), format!("ovs-shapes-{pid}-")];
    for e in std::fs::read_dir(temp).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !ours.iter().any(|o| name.starts_with(o)) {
            continue;
        }
        if e.path().is_dir() {
            clear_profile(&e.path());
        } else {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn tail_of(buf: &Mutex<String>) -> String {
    let s = buf.lock().map(|s| s.clone()).unwrap_or_default();
    let chars: Vec<char> = s.trim().chars().collect();
    chars[chars.len().saturating_sub(2000)..].iter().collect()
}

fn push_capped(buf: &Mutex<String>, line: &str) {
    if let Ok(mut s) = buf.lock() {
        s.push_str(line);
        s.push('\n');
        if s.len() > 100_000 {
            let cut = s.len() - 50_000;
            let cut = (cut..s.len()).find(|i| s.is_char_boundary(*i)).unwrap_or(0);
            s.drain(..cut);
        }
    }
}

type StderrLines = tokio::io::Lines<BufReader<tokio::process::ChildStderr>>;

/// Reads Chrome's stderr until `DevTools listening on ws://…`.
async fn devtools_url(
    pipe: tokio::process::ChildStderr,
    log: Arc<Mutex<String>>,
) -> Option<(String, StderrLines)> {
    let mut lines = BufReader::new(pipe).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if line.contains("DevTools listening on")
            && let Some(i) = line.find("ws://")
        {
            return Some((line[i..].trim().to_string(), lines));
        }
        push_capped(&log, &line);
    }
    None
}

async fn drain(mut lines: StderrLines, log: Arc<Mutex<String>>) {
    loop {
        match lines.next_line().await {
            Ok(Some(line)) => push_capped(&log, &line),
            Ok(None) => break,
            Err(_) => {
                // Non-UTF-8 output: skip the rest byte-wise.
                let mut sink = Vec::new();
                let _ = lines.into_inner().read_to_end(&mut sink).await;
                break;
            }
        }
    }
}

#[cfg(test)]
mod gpu_tests {
    use super::*;

    /// A page open while effect pages draw took a median 21 s and up to 68 s (IRL Tonight ep01, 2026-12-21): past
    /// chromiumoxide's default 30 s command timeout one open failed the whole render. Chrome is busy then, not gone.
    #[test]
    fn a_command_to_chrome_may_take_two_minutes() {
        assert!(handler_config().request_timeout >= Duration::from_secs(120));
        assert!(handler_config().viewport.is_none());
    }

    fn has(a: &[std::ffi::OsString], flag: &str) -> bool {
        a.iter().any(|x| x == flag)
    }

    /// 3D scenes (WebGL) render on the GPU: without these flags headless Chrome draws WebGL with SwiftShader on the
    /// CPU, many times slower. Chrome still falls back to SwiftShader by itself on a PC without a usable GPU.
    #[test]
    fn scenes_render_on_the_gpu_unless_switched_off() {
        let on = launch_args(Path::new("C:/p"), true, 1);
        assert!(has(&on, "--enable-gpu"), "{on:?}");
        if cfg!(windows) {
            assert!(has(&on, "--use-angle=d3d11"), "{on:?}");
        }
        // Only WebGL goes to the GPU; the rest of the page is drawn on the CPU, the same every time (see `gpu_args`).
        assert!(has(&on, "--disable-gpu-rasterization"), "{on:?}");
        assert!(has(&on, "--disable-gpu-compositing"), "{on:?}");
        let off = launch_args(Path::new("C:/p"), false, 1);
        assert!(!has(&off, "--enable-gpu"), "{off:?}");
        assert!(
            off.iter()
                .all(|x| !x.to_string_lossy().starts_with("--use-angle")),
            "{off:?}"
        );
        assert!(has(&on, "--proxy-server=http://127.0.0.1:1"), "{on:?}");
        assert!(has(&on, "--proxy-bypass-list=<-loopback>"), "{on:?}");
        assert!(scene_gpu_from(None));
        assert!(scene_gpu_from(Some("1")));
        assert!(!scene_gpu_from(Some("0")));
    }
}

#[cfg(test)]
mod left_tests {
    use super::*;

    /// A core that stops drops its browser and exits at once.
    #[test]
    fn a_dropped_browsers_profile_is_gone_when_the_process_exits() {
        let p = std::env::temp_dir().join(format!("ovs-chrome-0-{:08x}", fastrand::u32(..)));
        for n in 0..300 {
            std::fs::create_dir_all(p.join(n.to_string())).unwrap();
            std::fs::write(p.join(n.to_string()).join("x"), "x").unwrap();
        }
        remove_profile(p.clone());
        ended(Duration::from_secs(20));
        assert!(!p.exists());
    }

    #[test]
    fn only_what_that_core_left_goes() {
        let t = std::env::temp_dir().join(format!("ovs-left-{:08x}", fastrand::u32(..)));
        for d in [
            "ovs-chrome-41-ab/Default",
            "ovs-chrome-417-ab",
            "ovs-other-41-a",
        ] {
            std::fs::create_dir_all(t.join(d)).unwrap();
        }
        for f in [
            "ovs-shapes-41-0.png",
            "ovs-shapes-9-0.png",
            "ovs-chrome-41-ab/Default/x",
        ] {
            std::fs::write(t.join(f), "x").unwrap();
        }
        clear_left_in(&t, 41);
        let mut left: Vec<String> = std::fs::read_dir(&t)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["ovs-chrome-417-ab", "ovs-other-41-a", "ovs-shapes-9-0.png"]
        );
        std::fs::remove_dir_all(&t).unwrap();
    }
}

#[cfg(test)]
mod kill_tests {
    use super::*;

    /// A process: its pid, when it started (Windows gives a pid to the next process at once) and what it is.
    type Process = (u32, u64, String);

    fn processes() -> sysinfo::System {
        let mut sys = sysinfo::System::new().expect("the process list can be read");
        sys.refresh_processes_specifics(
            sysinfo::ProcessesToUpdate::All,
            true,
            sysinfo::ProcessRefreshKind::nothing().with_cmd(sysinfo::UpdateKind::Always),
        );
        sys
    }

    /// The processes below `root` (its children, theirs, …): Chrome's helpers (GPU, network, renderers). A process older
    /// than its parent is another's: Windows gives the number of one that ended to a new one.
    fn descendants(root: u32) -> Vec<Process> {
        let sys = processes();
        let mut found = vec![root];
        let mut i = 0;
        while i < found.len() {
            let parent = sysinfo::Pid::from_u32(found[i]);
            let since = sys.process(parent).map_or(0, |p| p.start_time());
            for (pid, p) in sys.processes() {
                let child = p.parent() == Some(parent) && p.start_time() >= since;
                if child && !found.contains(&pid.as_u32()) {
                    found.push(pid.as_u32());
                }
            }
            i += 1;
        }
        let what = |pid: &u32| {
            let p = &sys.processes()[&sysinfo::Pid::from_u32(*pid)];
            let kind = p.cmd().iter().map(|a| a.to_string_lossy());
            let kind: Vec<_> = kind.filter(|a| a.contains("type=")).collect();
            let name = format!("{} {}", p.name().to_string_lossy(), kind.join(" "));
            (*pid, p.start_time(), name)
        };
        found[1..].iter().map(what).collect()
    }

    /// Which of `all` still run. A process list that cannot be read fails the test: an empty answer would let it pass
    /// without looking.
    fn alive(all: &[Process]) -> Vec<Process> {
        let sys = processes();
        let same = |(pid, started, _): &&Process| {
            let p = sys.process(sysinfo::Pid::from_u32(*pid));
            p.is_some_and(|p| p.start_time() == *started)
        };
        all.iter().filter(same).cloned().collect()
    }

    /// `kill` ends Chrome at once, pages open or not, and leaves no profile folder behind.
    #[tokio::test(flavor = "multi_thread")]
    async fn kill_ends_chrome_with_its_pages_and_removes_its_profile() {
        let b = SceneBrowser::launch_gpu(false).await.unwrap();
        let _pages = [b.new_page().await.unwrap(), b.new_page().await.unwrap()];
        let profile = b.profile.clone();
        assert!(profile.is_dir());
        let t = std::time::Instant::now();
        b.kill().await;
        assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
        assert!(!profile.exists(), "{}", profile.display());
    }

    /// Chrome's helper processes (GPU, network, the renderers) end with it: none of the browser's descendants seen
    /// before `kill` is still running when it returns.
    #[tokio::test(flavor = "multi_thread")]
    async fn kill_leaves_none_of_chromes_helper_processes() {
        for gpu in [false, true] {
            let b = SceneBrowser::launch_gpu(gpu).await.unwrap();
            let _pages = [b.new_page().await.unwrap(), b.new_page().await.unwrap()];
            let root = b.child.as_ref().and_then(|c| c.id()).unwrap();
            let helpers = descendants(root);
            assert!(helpers.len() >= 3, "gpu {gpu}: {helpers:?}");
            // One that lives longer than Chrome is ended, not waited for.
            let t = std::time::Instant::now();
            b.kill().await;
            println!("gpu {gpu}: ended after {:?}", t.elapsed());
            let left = alive(&helpers);
            let t = std::time::Instant::now();
            while t.elapsed() < Duration::from_secs(10) && !alive(&left).is_empty() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert!(
                left.is_empty(),
                "gpu {gpu}: still running after kill: {left:?} of {helpers:?}; after {:?}: {:?}",
                t.elapsed(),
                alive(&left)
            );
        }
    }

    /// A render that is cancelled drops its browser: nothing of it stays either.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_browser_takes_its_helper_processes_along() {
        let b = SceneBrowser::launch_gpu(false).await.unwrap();
        let _page = b.new_page().await.unwrap();
        let root = b.child.as_ref().and_then(|c| c.id()).unwrap();
        let (helpers, profile) = (descendants(root), b.profile.clone());
        assert!(helpers.len() >= 3, "{helpers:?}");
        drop(b);
        let t = std::time::Instant::now();
        while t.elapsed() < Duration::from_secs(10)
            && (profile.exists() || !alive(&helpers).is_empty())
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(alive(&helpers), [], "of {helpers:?}");
        assert!(!profile.exists(), "{}", profile.display());
    }
}
