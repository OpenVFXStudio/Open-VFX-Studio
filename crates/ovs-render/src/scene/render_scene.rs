//! Port of `packages/render/src/scene/renderScene.ts`: renders a scene page frame by frame in headless Chrome and
//! pipes the PNG screenshots to ffmpeg, producing ProRes 4444 (with alpha) in `<project>/cache/scenes/<key>.mov`.
//!
//! - Cache key (same inputs and order as the TS key, so caches are shared): bundle hash, stable props, fps, output
//!   size, layout size, scene length, frame range; an opaque render (`alpha: false`) adds one more part.
//! - The bundle hash covers the page (and a folder scene's own files), not what else it loads from the project (a
//!   sibling script, a shared style sheet, an image through `asset()`). The sandbox notes every project file a render
//!   served; `<key>.json` keeps their size and modification time (`loads`), and a cached file whose loads changed on
//!   disk since is drawn again (same key, so the file is replaced).
//! - R37: the page lays out at the project size (`width`×`height`); `deviceScaleFactor` reaches the output size; the
//!   single-frame path renders only `start_frame .. start_frame + frames`.
//! - I8: one render per cache file at a time in this process; concurrent callers with the same key wait for it and
//!   then use its file (or render themselves if it failed or was cancelled).
//! - Cancellation (token or dropping the future) kills ffmpeg (and Chrome, when this call launched it) and leaves no
//!   partial file.
use super::browser::SceneBrowser;
use super::sandbox::{
    SCENE_ASSET_BASE, SCENE_LIBS_URL, SCENE_ORIGIN, Serve, said, sandbox_page, scene_page_url,
};
use super::{
    RenderError, at_head_start, bundle_scene, import_map, opened_when_ready, scene_runtime_path,
    sha,
};
use crate::js::{js_json_number, js_num};
use base64::Engine as _;
use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::dom::Rgba;
use chromiumoxide::cdp::browser_protocol::emulation::{
    SetDefaultBackgroundColorOverrideParams, SetDeviceMetricsOverrideParams,
};
use chromiumoxide::cdp::browser_protocol::network::{
    EnableParams as NetworkEnable, EventLoadingFailed, EventLoadingFinished,
    EventRequestWillBeSent, EventResponseReceived, InitiatorType, ResourceType,
};
use chromiumoxide::cdp::browser_protocol::page::{
    AddScriptToEvaluateOnNewDocumentParams, CaptureScreenshotFormat, CaptureScreenshotParams,
    NavigateParams,
};
use chromiumoxide::cdp::js_protocol::runtime::{
    EnableParams as RuntimeEnable, EvaluateParams, EventExceptionThrown, ExceptionDetails,
};
use futures::{FutureExt, StreamExt};
use ovs_media::{CancellationToken, ProgressFn, ffmpeg_path, with_temp_output};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

/// `page.tsx`'s hold timeout (its default when the config names none); passed explicitly in `__OVS_CONFIG__`.
pub const HOLD_TIMEOUT_MS: u64 = 30_000;
/// How long one load/ready/seek may take. A little longer than the hold timeout so the page's own error (which names
/// the stuck holds) wins over ours.
const SEEK_TIMEOUT: Duration = Duration::from_millis(HOLD_TIMEOUT_MS + 5_000);
/// More time for each frame a seek has to play through (an HTML scene's clock only goes forward, frame by frame).
const PER_FRAME: Duration = Duration::from_millis(50);

/// How long a seek from `from` (the page's last frame; `None` when new) to `to` may take.
fn seek_timeout(from: Option<u32>, to: u32) -> Duration {
    let steps = match from {
        Some(f) if f <= to => to - f,
        _ => to,
    };
    SEEK_TIMEOUT + PER_FRAME * steps
}

/// One scene render. Build with [`SceneRenderReq::new`] and adjust the public fields.
pub struct SceneRenderReq {
    pub project_dir: PathBuf,
    /// The scene file, relative to the project (P25: it must be inside the project).
    pub src: String,
    pub props: Value,
    pub fps: f64,
    /// R37: the layout size (what `useScene()` reports): the project size.
    pub width: u32,
    pub height: u32,
    /// The output pixel size; `deviceScaleFactor = min(out_width / width, out_height / height)`.
    pub out_width: u32,
    pub out_height: u32,
    /// The scene's length (`useScene().durationInFrames`).
    pub duration_in_frames: u32,
    /// R37 single-frame path: the first frame to render (default 0) and how many (default the rest of the scene).
    pub start_frame: u32,
    pub frames: Option<u32>,
    /// ProRes 4444 with alpha (`yuva444p10le`, transparent page background; the default) or opaque (`yuv444p10le`).
    pub alpha: bool,
    /// When set, the cached `.mov` is copied here and this path returned; else the cache path is returned (R21).
    pub out_file: Option<PathBuf>,
    /// The prebuilt scene runtime; default `scene_runtime_path()` (P6).
    pub runtime_js: Option<PathBuf>,
    /// Reuse a launched browser (left open); otherwise one is launched and closed here.
    pub browser: Option<Arc<SceneBrowser>>,
    pub cancel: Option<CancellationToken>,
    /// Called with 0..1 after each frame.
    pub on_progress: Option<ProgressFn>,
    /// How many pages render frames in turns (`None`: as many as this PC suits). The output is the same either way.
    pub pages: Option<u32>,
    /// Chrome's fast PNG encoding for the screenshots (lighter compression; PNG is lossless, so the same pixels).
    pub fast_capture: bool,
}

impl SceneRenderReq {
    /// A render of the whole scene at its layout size, with alpha and empty props.
    pub fn new(
        project_dir: impl Into<PathBuf>,
        src: impl Into<String>,
        fps: f64,
        width: u32,
        height: u32,
        duration_in_frames: u32,
    ) -> Self {
        SceneRenderReq {
            project_dir: project_dir.into(),
            src: src.into(),
            props: json!({}),
            fps,
            width,
            height,
            out_width: width,
            out_height: height,
            duration_in_frames,
            start_frame: 0,
            frames: None,
            alpha: true,
            out_file: None,
            runtime_js: None,
            browser: None,
            cancel: None,
            on_progress: None,
            pages: None,
            fast_capture: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneRenderOutput {
    pub out_file: PathBuf,
    /// True when the file came from the cache (or from a concurrent render of the same key).
    pub cached: bool,
}

/// Resolved geometry and frame range of one render.
struct Plan {
    layout_w: u32,
    layout_h: u32,
    scale: f64,
    out_w: u32,
    out_h: u32,
    start: u32,
    count: u32,
}

fn plan_of(r: &SceneRenderReq) -> Result<Plan, RenderError> {
    if r.width == 0 || r.height == 0 || r.out_width == 0 || r.out_height == 0 {
        return Err(RenderError::BadRequest(format!(
            "bad size: layout {}x{}, output {}x{}",
            r.width, r.height, r.out_width, r.out_height
        )));
    }
    if !(r.fps.is_finite() && r.fps > 0.0) {
        return Err(RenderError::BadRequest(format!("bad fps {}", r.fps)));
    }
    let scale = (r.out_width as f64 / r.width as f64).min(r.out_height as f64 / r.height as f64);
    let start = r.start_frame;
    let count = match r.frames {
        Some(n) => n as i64,
        None => r.duration_in_frames as i64 - start as i64,
    };
    if count < 1 {
        return Err(RenderError::BadRequest(format!(
            "bad frame range: start {start}, count {count}"
        )));
    }
    let px = |n: u32| (crate::js::js_round(n as f64 * scale) as u32).max(1);
    Ok(Plan {
        layout_w: r.width,
        layout_h: r.height,
        scale,
        out_w: px(r.width),
        out_h: px(r.height),
        start,
        count: count as u32,
    })
}

/// `stableStringify` from `renderScene.ts`: JSON with object keys sorted (by UTF-16 code units, as JS `sort()`),
/// numbers printed as JavaScript does.
pub fn stable_stringify(v: &Value) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.as_f64().map(js_num).unwrap_or_else(|| "null".into()),
        Value::String(s) => serde_json::to_string(s).unwrap_or_default(),
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(stable_stringify).collect::<Vec<_>>().join(",")
        ),
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            let parts: Vec<String> = keys
                .into_iter()
                .map(|k| {
                    format!(
                        "{}:{}",
                        serde_json::to_string(k).unwrap_or_default(),
                        stable_stringify(&o[k])
                    )
                })
                .collect();
            format!("{{{}}}", parts.join(","))
        }
    }
}

/// I8: per-cache-file locks; the map entry lives while anyone holds or waits for it.
static INFLIGHT: LazyLock<Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> =
    LazyLock::new(Default::default);

async fn cancellable<T>(
    cancel: Option<&CancellationToken>,
    fut: impl Future<Output = T>,
) -> Result<T, RenderError> {
    match cancel {
        Some(tok) => tokio::select! {
            v = fut => Ok(v),
            () = tok.cancelled() => Err(RenderError::Cancelled),
        },
        None => Ok(fut.await),
    }
}

/// A scene render with its page bundled and its cache file named: [`prepare_scene`], then [`render_prepared`]. A
/// timeline render prepares every scene first, so it knows which ones the cache already holds.
pub struct PreparedScene {
    req: SceneRenderReq,
    plan: Plan,
    runtime: PathBuf,
    bundle: super::SceneBundle,
    cached_file: PathBuf,
    key: String,
}

impl PreparedScene {
    /// Whether the cache already holds this render (rendering it is then only a file lookup).
    pub async fn is_cached(&self) -> bool {
        cache_holds(&self.req.project_dir, &self.cached_file, self.plan.count).await
    }

    /// Called with 0..1 after each frame.
    pub fn set_progress(&mut self, f: ProgressFn) {
        self.req.on_progress = Some(f);
    }

    /// Draws in this browser (left open) instead of launching one.
    pub fn set_browser(&mut self, b: Arc<SceneBrowser>) {
        self.req.browser = Some(b);
    }
}

/// Bundles the scene and names its cache file, without rendering.
pub async fn prepare_scene(req: SceneRenderReq) -> Result<PreparedScene, RenderError> {
    if req.cancel.as_ref().is_some_and(|c| c.is_cancelled()) {
        return Err(RenderError::Cancelled);
    }
    let plan = plan_of(&req)?;
    let runtime = match req.runtime_js.clone() {
        Some(p) => p,
        None => tokio::task::spawn_blocking(scene_runtime_path)
            .await
            .map_err(|e| RenderError::Browser(format!("scene runtime lookup failed: {e}")))?,
    };
    let bundle = bundle_scene(&req.project_dir, &req.src, &runtime).await?;
    let props = stable_stringify(&req.props);
    let mut parts: Vec<String> = vec![
        bundle.hash.clone(),
        props,
        js_num(req.fps),
        format!("{}x{}", plan.out_w, plan.out_h),
        format!("layout {}x{}", plan.layout_w, plan.layout_h),
        req.duration_in_frames.to_string(),
        format!("frames {}+{}", plan.start, plan.count),
    ];
    if !req.alpha {
        parts.push("opaque".into());
    }
    // What was drawn before a page waited for its fonts and pictures may have measured them wrong.
    if bundle.markup {
        parts.push("opened when ready".into());
    }
    let key = sha(&parts.iter().map(|s| s.as_bytes()).collect::<Vec<_>>());
    let cached_file = ovs_media::cache_of(&req.project_dir)
        .join("scenes")
        .join(format!("{key}.mov"));
    Ok(PreparedScene {
        req,
        plan,
        runtime,
        bundle,
        cached_file,
        key,
    })
}

/// Renders (or reuses) a scene; see the module docs.
pub async fn render_scene(req: SceneRenderReq) -> Result<SceneRenderOutput, RenderError> {
    render_prepared(prepare_scene(req).await?).await
}

/// Renders (or reuses) a prepared scene.
pub async fn render_prepared(p: PreparedScene) -> Result<SceneRenderOutput, RenderError> {
    let PreparedScene {
        mut req,
        plan,
        runtime,
        bundle,
        cached_file,
        key,
    } = p;
    let cancel = req.cancel.clone();
    if cancel.as_ref().is_some_and(|c| c.is_cancelled()) {
        return Err(RenderError::Cancelled);
    }
    let dir = ovs_media::cache_of(&req.project_dir).join("scenes");

    let lock = {
        let mut map = INFLIGHT.lock().expect("inflight map");
        map.entry(cached_file.clone()).or_default().clone()
    };
    let result = async {
        // Someone else may be rendering the same file: wait for them, then use theirs (or render ourselves if theirs
        // failed or was cancelled).
        let _guard = cancellable(cancel.as_ref(), lock.lock()).await?;
        if cache_holds(&req.project_dir, &cached_file, plan.count).await {
            let out = deliver(&cached_file, req.out_file.as_deref()).await?;
            return Ok(SceneRenderOutput {
                out_file: out,
                cached: true,
            });
        }
        tokio::fs::create_dir_all(&dir).await?;
        // I4: the page is served from a synthetic origin; asset() resolves there and only project files are reachable.
        let inject = format!(
            "<script>globalThis.__OVS_ASSET_BASE__={};{GONE_JS}globalThis.__ovsNotThere=[];addEventListener('error',(e)=>{{const g=ovsGone(e);if(g)__ovsNotThere.push(g)}},true);</script>",
            serde_json::to_string(SCENE_ASSET_BASE).unwrap_or_default()
        );
        // First in the head (never before the doctype, which would switch the page to quirks mode).
        let html = at_head_start(&bundle.html, &inject);
        // An HTML scene imports the checked libraries by name.
        let html = match bundle.page_path {
            Some(_) => at_head_start(&html, &import_map(SCENE_LIBS_URL, "")),
            None => html,
        };
        let html = match bundle.markup {
            true => opened_when_ready(&html),
            false => html,
        };
        let own = match req.browser {
            Some(_) => None,
            None => Some(cancellable(cancel.as_ref(), SceneBrowser::launch()).await??),
        };
        let progress = req.on_progress.take();
        let loads = super::sandbox::Loads::default();
        let r = {
            let browser: &SceneBrowser = match (&req.browser, &own) {
                (Some(b), _) => b,
                (None, Some(b)) => b,
                (None, None) => unreachable!("a browser is launched when none is passed in"),
            };
            let serve = Serve {
                page_url: Arc::new(scene_page_url(bundle.page_path.as_deref())),
                libs: Arc::new(runtime.with_file_name("scene-libs")),
                loads: loads.clone(),
                pages: Default::default(),
            };
            with_temp_output(&cached_file, |tmp| {
                encode(browser, Arc::new(html), serve, tmp, &req, &plan, progress)
            })
            .await
        };
        if let Some(b) = own {
            b.close().await;
        }
        r?;
        let meta = json!({
            "src": req.src,
            "props": req.props,
            "fps": js_json_number(req.fps),
            "width": plan.out_w,
            "height": plan.out_h,
            "layoutWidth": plan.layout_w,
            "layoutHeight": plan.layout_h,
            "durationInFrames": req.duration_in_frames,
            "startFrame": plan.start,
            "frameCount": plan.count,
            "absentAsked": true,
        });
        let mut meta = meta;
        if !req.alpha {
            meta["alpha"] = json!(false);
        }
        let files = loads.all();
        let (project, cached) = (req.project_dir.clone(), cached_file.clone());
        (meta["loads"], meta["whole"]) = tokio::task::spawn_blocking(move || {
            (stamp_loads(&project, &files), json!(file_stamp(&cached)))
        })
        .await
        .map_err(std::io::Error::other)?;
        tokio::fs::write(dir.join(format!("{key}.json")), meta.to_string()).await?;
        let out = deliver(&cached_file, req.out_file.as_deref()).await?;
        Ok(SceneRenderOutput {
            out_file: out,
            cached: false,
        })
    }
    .await;
    {
        let mut map = INFLIGHT.lock().expect("inflight map");
        // Ours + the map's: nobody else holds or waits for this key.
        if map
            .get(&cached_file)
            .is_some_and(|l| Arc::strong_count(l) <= 2)
        {
            map.remove(&cached_file);
        }
    }
    result
}

/// A file's size and modification time (`None`: it cannot be read). Blocking.
pub fn file_stamp(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    let t = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some(format!("{}:{t}", m.len()))
}

/// `[[path, stamp]]` of the project files a render loaded (stamp null: it was not there), paths relative to the project.
/// Blocking.
fn stamp_loads(project: &Path, files: &[(PathBuf, Option<String>)]) -> Value {
    let root = std::fs::canonicalize(project)
        .map(ovs_media::platform::strip_verbatim)
        .unwrap_or_else(|_| project.to_path_buf());
    let list: Vec<Value> = files
        .iter()
        .filter_map(|(f, stamp)| {
            let rel = f
                .strip_prefix(&root)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            Some(json!([rel, stamp]))
        })
        .collect();
    Value::Array(list)
}

/// Whether the cache holds this render: its file is there with all `count` frames, and no project file it loaded (as
/// `<key>.json` notes) has changed on disk since. The note's `whole` is the stamp of the file whose frames were counted
/// when it was made; any other file has them counted here. A note without `loads` (written before they were noted)
/// trusts the project files.
async fn cache_holds(project: &Path, cached_file: &Path, count: u32) -> bool {
    let (project, cached) = (project.to_path_buf(), cached_file.to_path_buf());
    // Whether it holds, and whether its frames were counted.
    let (holds, counted) = tokio::task::spawn_blocking(move || {
        let Some(stamp) = file_stamp(&cached) else {
            return (false, false);
        };
        let meta = std::fs::read_to_string(cached.with_extension("json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok());
        let counted = meta.as_ref().is_some_and(|m| m["whole"] == json!(stamp));
        let Some(loads) = meta.as_ref().and_then(|m| m["loads"].as_array()) else {
            return (true, counted);
        };
        // Drawn by an OVS that did not ask whether the page goes without a file that is not there: asked now.
        let asked = meta.as_ref().is_some_and(|m| m["absentAsked"] == true);
        let same = loads.iter().all(|l| match l[0].as_str() {
            Some(rel) => {
                file_stamp(&project.join(rel)).as_deref() == l[1].as_str()
                    && (asked || !l[1].is_null())
            }
            None => false,
        });
        (same, counted)
    })
    .await
    .unwrap_or_default();
    holds && (counted || whole(cached_file, count).await.is_ok())
}

/// An error unless the scene's file has all `count` frames: ffmpeg skips a picture it cannot read and still calls the
/// encode a success, and the scene would run ahead of the timeline and end early.
async fn whole(file: &Path, count: u32) -> Result<(), RenderError> {
    let has = ovs_media::frame_count(file).await?;
    if has == u64::from(count) {
        return Ok(());
    }
    Err(RenderError::Ffmpeg(format!(
        "the scene's file has {has} of its {count} frames"
    )))
}

async fn deliver(cached: &Path, out_file: Option<&Path>) -> Result<PathBuf, RenderError> {
    let Some(out) = out_file else {
        return Ok(cached.to_path_buf());
    };
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        tokio::fs::create_dir_all(parent).await?;
    }
    with_temp_output(out, |tmp| async move {
        tokio::fs::copy(cached, tmp).await?;
        Ok::<_, RenderError>(())
    })
    .await?;
    Ok(out.to_path_buf())
}

fn exception_text(d: &ExceptionDetails) -> String {
    d.exception
        .as_ref()
        .and_then(|e| e.description.clone())
        .unwrap_or_else(|| d.text.clone())
}

/// Evaluates `expr` (awaiting a returned promise); a thrown error or rejection is `Err(message)`.
async fn eval(page: &Page, expr: &str) -> Result<(), String> {
    let params = EvaluateParams::builder()
        .expression(expr)
        .await_promise(true)
        .return_by_value(true)
        .build()
        .map_err(|e| e.to_string())?;
    let res = page.execute(params).await.map_err(|e| e.to_string())?;
    match &res.result.exception_details {
        Some(d) => Err(exception_text(d)),
        None => Ok(()),
    }
}

/// Closes the page when dropped (also when the render future is dropped mid-way), without blocking.
struct PageGuard(Vec<Page>, Vec<tokio::task::JoinHandle<()>>);
impl Drop for PageGuard {
    fn drop(&mut self) {
        for t in &self.1 {
            t.abort();
        }
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            for p in self.0.drain(..) {
                rt.spawn(async move {
                    let _ = tokio::time::timeout(Duration::from_secs(5), p.close()).await;
                });
            }
        }
    }
}

/// One scene page, loaded and ready: it seeks to a frame and screenshots it.
struct ScenePage {
    page: Page,
    exceptions: chromiumoxide::listeners::EventStream<EventExceptionThrown>,
    net: NetWatch,
    /// The frame the page last showed.
    at: Option<u32>,
}

/// What the page asked the network for, so an error can name what failed to load or never finished.
struct NetWatch {
    sent: chromiumoxide::listeners::EventStream<EventRequestWillBeSent>,
    finished: chromiumoxide::listeners::EventStream<EventLoadingFinished>,
    failed: chromiumoxide::listeners::EventStream<EventLoadingFailed>,
    answered: chromiumoxide::listeners::EventStream<EventResponseReceived>,
    pending: HashMap<String, String>,
    errors: Vec<String>,
    /// Loads the page's markup asks for (images, stylesheets, scripts in the HTML; fonts): one that fails fails the
    /// frame. What a scene loads from its script it handles itself.
    required: std::collections::HashSet<String>,
    missing: Vec<String>,
    /// Pictures and videos of the project the page asked for that are not there, and fonts. Whether the page goes without
    /// them it says itself (absent.js).
    absent: [std::collections::BTreeSet<String>; 2],
}

const ABSENT_JS: &str = include_str!("absent.js");

/// Names a script or a style of the page that is not there (gone.js; the preview's page uses it too).
pub const GONE_JS: &str = include_str!("gone.js");

impl NetWatch {
    /// Takes in the events so far (without waiting).
    fn drain(&mut self) {
        while let Some(Some(ev)) = self.sent.next().now_or_never() {
            if !ev.request.url.starts_with("data:") {
                self.pending
                    .insert(ev.request_id.inner().clone(), ev.request.url.clone());
                // An HTML scene's markup is written piece by piece (open_when_ready.js).
                let written = || {
                    let stack = ev.initiator.stack.as_ref()?;
                    Some(stack.call_frames.first()?.function_name == "ovsWrite")
                };
                let markup =
                    ev.initiator.r#type == InitiatorType::Parser || written().unwrap_or(false);
                let asset = matches!(
                    ev.r#type,
                    Some(ResourceType::Font | ResourceType::Stylesheet)
                );
                if markup || asset {
                    self.required.insert(ev.request_id.inner().clone());
                }
            }
        }
        while let Some(Some(ev)) = self.answered.next().now_or_never() {
            let kind = match ev.r#type {
                ResourceType::Image | ResourceType::Media => 0,
                ResourceType::Font => 1,
                _ => continue,
            };
            if ev.response.status == 404 && ev.response.url.starts_with(SCENE_ASSET_BASE) {
                self.absent[kind].insert(ev.response.url.clone());
            }
        }
        while let Some(Some(ev)) = self.finished.next().now_or_never() {
            self.pending.remove(ev.request_id.inner());
        }
        while let Some(Some(ev)) = self.failed.next().now_or_never() {
            if let Some(url) = self.pending.remove(ev.request_id.inner()) {
                // Of a project file Chrome's reason says nothing: it is not there, or OVS may not read it.
                let e = match url.starts_with(SCENE_ASSET_BASE) {
                    true => said(&url),
                    false => format!("{url} ({})", ev.error_text),
                };
                if self.required.remove(ev.request_id.inner()) && !self.missing.contains(&e) {
                    self.missing.push(e.clone());
                }
                if !self.errors.contains(&e) {
                    self.errors.push(e);
                }
            }
        }
    }

    /// What the page's markup asked for and could not load, as a scene error message.
    fn missing(&mut self) -> Option<String> {
        self.drain();
        (!self.missing.is_empty()).then(|| {
            format!(
                "Could not load what the page asks for: {}",
                self.missing
                    .iter()
                    .take(5)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
    }

    /// `message` plus the loads that failed and, when `timed_out`, the ones still going.
    fn explain(&mut self, message: String, timed_out: bool) -> String {
        self.drain();
        let mut m = message;
        if !self.errors.is_empty() {
            m.push_str(&format!(
                "
Could not load: {}",
                self.errors
                    .iter()
                    .take(5)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if timed_out && !self.pending.is_empty() {
            let mut p: Vec<String> = self.pending.values().map(|u| said(u)).collect();
            p.sort();
            m.push_str(&format!(
                "
Still loading: {}",
                p.iter()
                    .take(5)
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        m
    }
}

impl ScenePage {
    /// The first uncaught page error (puppeteer's `pageerror`), drained without waiting: the event is queued before
    /// the reply to the evaluate that triggered it.
    fn page_error(&mut self) -> Option<String> {
        let mut first = None;
        while let Some(Some(ev)) = self.exceptions.next().now_or_never() {
            if first.is_none() {
                first = Some(exception_text(&ev.exception_details));
            }
        }
        first
    }

    /// What the page goes without now, as a scene error message: what its markup asked for and could not load, or a
    /// picture, a video or a font of the project that is not there.
    async fn missing(&mut self) -> Result<Option<String>, String> {
        if let Some(m) = self.net.missing() {
            return Ok(Some(m));
        }
        let [pictures, fonts] = &self.net.absent;
        if pictures.is_empty() && fonts.is_empty() {
            return Ok(None);
        }
        let ask = format!(
            "{ABSENT_JS};ovsAbsent({}, {})",
            json!(pictures),
            json!(fonts)
        );
        let gone = self
            .page
            .evaluate_expression(ask)
            .await
            .map_err(|e| e.to_string())?;
        let gone: Vec<String> = gone.into_value().map_err(|e| e.to_string())?;
        let names: Vec<String> = gone.iter().take(5).map(|u| said(u)).collect();
        Ok((!names.is_empty()).then(|| {
            format!(
                "Could not load what the page asks for: {}",
                names.join(", ")
            )
        }))
    }

    /// Seeks to `frame` and returns its screenshot (PNG bytes).
    async fn frame(
        &mut self,
        browser: &SceneBrowser,
        frame: u32,
        fast: bool,
    ) -> Result<Vec<u8>, RenderError> {
        let scene_err = |message: String| RenderError::Scene { frame, message };
        let limit = seek_timeout(self.at, frame);
        let seek = tokio::time::timeout(
            limit,
            eval(
                &self.page,
                &format!("window.__ovs.seek({frame}).then(() => true)"),
            ),
        )
        .await
        .map_err(|_| {
            let m = format!("seek({frame}) timed out after {}s", limit.as_secs());
            scene_err(self.net.explain(m, true))
        })?;
        self.at = Some(frame);
        let page_error = self.page_error();
        if let Err(e) = seek {
            return Err(scene_err(self.net.explain(page_error.unwrap_or(e), false)));
        }
        if let Some(e) = page_error {
            return Err(scene_err(self.net.explain(e, false)));
        }
        if let Some(m) = self.missing().await.map_err(scene_err)? {
            return Err(scene_err(m));
        }
        let shot = CaptureScreenshotParams {
            format: Some(CaptureScreenshotFormat::Png),
            capture_beyond_viewport: Some(false),
            from_surface: Some(true),
            optimize_for_speed: Some(fast),
            ..Default::default()
        };
        let png = self
            .page
            .execute(shot)
            .await
            .map_err(|e| browser.err(format!("screenshot of frame {frame} failed: {e}")))?;
        let data: &str = png.result.data.as_ref();
        base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|e| RenderError::Browser(format!("bad screenshot data: {e}")))
    }
}

/// How many pages render a scene's frames in turns on this PC: the fewest of what each limit allows.
/// - Cores: half the logical cores (each page runs scripts and encodes screenshots), at most 6.
/// - Free memory: half of what is free now, at ~180 MB a 1080p page and ~360 MB a 4K one. Measured: a page
///   holds ~90 MB at 1080p and ~105 MB at 4K (a title scene); the budget is about twice that for heavier scenes.
/// - Output size: bigger frames gain less from more pages (measured: 4K was no faster with 6 pages than with 3), so
///   6 up to 1080p, 3 at 4K.
/// - Frames: never more pages than frames.
///
/// `free_memory`: bytes free now, `None` when it could not be read (then at most 2). Always at least 1.
/// The measurements behind these numbers, and how to take them again: ARCHITECTURE.md (Open-VFX-Studio-dev), "Scene rendering speed".
pub fn scene_pages_for(
    logical_cores: u32,
    free_memory: Option<u64>,
    out_w: u32,
    out_h: u32,
    frames: u32,
) -> u32 {
    const MB: f64 = 1_048_576.0;
    let p1080 = 1920.0 * 1080.0;
    let pixels = (out_w.max(1) as f64) * (out_h.max(1) as f64);
    let by_cores = (logical_cores / 2).clamp(1, 6);
    let by_size = ((12.0 * p1080 / pixels).ceil() as u32).clamp(2, 6);
    // Memory grows with the frame size, but far slower than the pixels (1080p ~90 MB, 4K ~105 MB): 180 MB at 1080p,
    // 360 MB at 4K.
    let per_page = 180.0 * MB * (1.0 + (pixels / p1080 - 1.0) / 3.0).max(0.5);
    let by_memory = match free_memory {
        Some(free) => ((free as f64 * 0.5) / per_page).floor() as u32,
        None => 2,
    };
    by_cores.min(by_size).min(by_memory).min(frames).max(1)
}

/// `OVS_SCENE_PAGES` when set (1–16), else [`scene_pages_for`] with this PC's cores and the memory free right now.
fn default_pages(out_w: u32, out_h: u32, frames: u32) -> u32 {
    if let Some(n) = std::env::var("OVS_SCENE_PAGES")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
    {
        return n.clamp(1, 16);
    }
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get() as u32);
    let free = sysinfo::System::new().ok().map(|mut s| {
        s.refresh_memory();
        s.available_memory()
    });
    scene_pages_for(cores, free, out_w, out_h, frames)
}

/// Opens a page, lays it out, loads the scene and waits until it is ready. Failures report the first frame.
async fn open_scene_page(
    browser: &SceneBrowser,
    html: Arc<String>,
    serve: Serve,
    req: &SceneRenderReq,
    plan: &Plan,
    guard: &mut PageGuard,
) -> Result<ScenePage, RenderError> {
    let cancel = req.cancel.as_ref();
    let page = cancellable(cancel, browser.new_page()).await??;
    guard.0.push(page.clone());
    let cdp = |what: &'static str| {
        move |e: chromiumoxide::error::CdpError| browser.err(format!("{what}: {e}"))
    };

    // R37: lay out at the project size; the device scale factor yields the output size.
    page.execute(SetDeviceMetricsOverrideParams::new(
        plan.layout_w as i64,
        plan.layout_h as i64,
        plan.scale,
        false,
    ))
    .await
    .map_err(cdp("cannot set the viewport"))?;
    if req.alpha {
        // `omitBackground`: a transparent default background, so the PNGs carry alpha.
        let bg = SetDefaultBackgroundColorOverrideParams {
            color: Some(Rgba {
                r: 0,
                g: 0,
                b: 0,
                a: Some(0.0),
            }),
        };
        page.execute(bg)
            .await
            .map_err(cdp("cannot clear the page background"))?;
    }
    let exceptions = page
        .event_listener::<EventExceptionThrown>()
        .await
        .map_err(cdp("cannot listen for page errors"))?;
    page.execute(RuntimeEnable::default())
        .await
        .map_err(cdp("cannot enable the runtime"))?;
    let listen =
        |e: chromiumoxide::error::CdpError| browser.err(format!("cannot watch the network: {e}"));
    let net = NetWatch {
        sent: page
            .event_listener::<EventRequestWillBeSent>()
            .await
            .map_err(listen)?,
        finished: page
            .event_listener::<EventLoadingFinished>()
            .await
            .map_err(listen)?,
        failed: page
            .event_listener::<EventLoadingFailed>()
            .await
            .map_err(listen)?,
        answered: page
            .event_listener::<EventResponseReceived>()
            .await
            .map_err(listen)?,
        pending: HashMap::new(),
        errors: Vec::new(),
        required: Default::default(),
        missing: Vec::new(),
        absent: Default::default(),
    };
    page.execute(NetworkEnable::default())
        .await
        .map_err(cdp("cannot watch the network"))?;
    let config = json!({
        "fps": js_json_number(req.fps),
        "width": plan.layout_w,
        "height": plan.layout_h,
        "durationInFrames": req.duration_in_frames,
        "props": req.props,
        "holdTimeoutMs": HOLD_TIMEOUT_MS,
    });
    // The page's own list of its loads (gone.js and absent.js read it) would stop at 250.
    page.execute(AddScriptToEvaluateOnNewDocumentParams::new(format!(
        "globalThis.__OVS_CONFIG__={config};performance.setResourceTimingBufferSize(1e6);"
    )))
    .await
    .map_err(cdp("cannot inject the scene config"))?;
    let page_url = serve.page_url.clone();
    let sandbox = sandbox_page(&page, &req.project_dir, html, serve).await?;
    guard.1.push(sandbox);
    let mut sp = ScenePage {
        page,
        exceptions,
        net,
        at: None,
    };

    let start = plan.start;
    let scene_err = |message: String| RenderError::Scene {
        frame: start,
        message,
    };
    let load = async {
        sp.page
            .execute(NavigateParams::new(page_url.as_str()))
            .await
            .map_err(|e| e.to_string())?;
        // Wait for the new document's load event. An evaluation can land in the outgoing document while the
        // navigation commits (context destroyed, or still about:blank): poll until the scene page has loaded.
        let path = url::Url::parse(&page_url)
            .map(|u| u.path().to_string())
            .unwrap_or_default();
        let probe = format!(
            "location.origin === {} && location.pathname === {} && document.readyState === 'complete'",
            serde_json::to_string(SCENE_ORIGIN).unwrap_or_default(),
            serde_json::to_string(&path).unwrap_or_default()
        );
        loop {
            let params = EvaluateParams::builder()
                .expression(probe.clone())
                .return_by_value(true)
                .build()
                .map_err(|e| e.to_string())?;
            if let Ok(res) = sp.page.execute(params).await
                && res.result.exception_details.is_none()
                && res.result.result.value == Some(Value::Bool(true))
            {
                return Ok::<(), String>(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let loaded = cancellable(cancel, tokio::time::timeout(SEEK_TIMEOUT, load)).await?;
    let Ok(loaded) = loaded else {
        return Err(scene_err(
            sp.net.explain("page load timed out".into(), true),
        ));
    };
    loaded.map_err(scene_err)?;
    let ready = cancellable(
        cancel,
        tokio::time::timeout(
            SEEK_TIMEOUT,
            eval(&sp.page, "Promise.resolve(window.__ovsOpened).then(() => window.__ovs.ready).then(() => true)"),
        ),
    )
    .await?;
    let Ok(ready) = ready else {
        return Err(scene_err(
            sp.net.explain("scene ready timed out".into(), true),
        ));
    };
    let page_error = sp.page_error();
    if let Err(e) = ready {
        return Err(scene_err(sp.net.explain(page_error.unwrap_or(e), false)));
    }
    if let Some(e) = page_error {
        return Err(scene_err(sp.net.explain(e, false)));
    }
    if let Some(m) = sp.missing().await.map_err(scene_err)? {
        return Err(scene_err(m));
    }
    let gone = sp
        .page
        .evaluate("[...new Set(__ovsNotThere)].join(', ')")
        .await;
    let gone = gone.ok().and_then(|r| r.into_value::<String>().ok());
    if let Some(gone) = gone.filter(|g| !g.is_empty()) {
        return Err(scene_err(format!(
            "Could not load what the page asks for: {gone}"
        )));
    }
    Ok(sp)
}

async fn encode(
    browser: &SceneBrowser,
    html: Arc<String>,
    serve: Serve,
    tmp: PathBuf,
    req: &SceneRenderReq,
    plan: &Plan,
    mut progress: Option<ProgressFn>,
) -> Result<(), RenderError> {
    let cancel = req.cancel.as_ref();
    let ffmpeg = tokio::task::spawn_blocking(ffmpeg_path)
        .await
        .map_err(|e| RenderError::Browser(format!("ffmpeg lookup failed: {e}")))??;

    // Several pages take the frames in turns (each frame is a pure function of its number); the screenshots are
    // written to ffmpeg in frame order. Never more pages than frames.
    let wanted = req
        .pages
        .unwrap_or_else(|| default_pages(plan.out_w, plan.out_h, plan.count))
        .max(1)
        .min(plan.count.max(1));
    let mut guard = PageGuard(Vec::new(), Vec::new());
    let mut pages = Vec::with_capacity(wanted as usize);
    for _ in 0..wanted {
        pages.push(
            open_scene_page(browser, html.clone(), serve.clone(), req, plan, &mut guard).await?,
        );
    }

    // The screenshot is layout × scale; the scale filter pins the exact output size (a no-op when it already matches).
    let mut cmd = Command::new(&ffmpeg);
    cmd.args(["-y", "-v", "error", "-f", "image2pipe", "-framerate"])
        .arg(js_num(req.fps))
        .args(["-c:v", "png", "-i", "pipe:0", "-vf"])
        .arg(format!("scale={}:{}:flags=lanczos", plan.out_w, plan.out_h))
        .args(["-c:v", "prores_ks", "-profile:v", "4444", "-pix_fmt"])
        .arg(if req.alpha {
            "yuva444p10le"
        } else {
            "yuv444p10le"
        })
        .args(["-vendor", "apl0", "-frames:v"])
        .arg(plan.count.to_string())
        .arg(&tmp)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(ovs_media::quiet_flags());
    let mut ff = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            RenderError::MissingTool {
                tool: "ffmpeg".into(),
                hint: " (set OVS_FFMPEG or put it on PATH)".into(),
            }
        } else {
            RenderError::Io(e)
        }
    })?;
    ovs_media::started::note(&ffmpeg, ff.id());
    let mut stdin = ff.stdin.take().expect("piped stdin");
    let mut stderr_pipe = ff.stderr.take().expect("piped stderr");
    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        let _ = stderr_pipe.read_to_end(&mut buf).await;
        String::from_utf8_lossy(&buf).into_owned()
    });

    let end = plan.start + plan.count;
    let fast = req.fast_capture;
    let frames = async {
        let mut next = plan.start;
        while next < end {
            // One frame per page, captured together, written in order.
            let batch: Vec<u32> = (next..end).take(pages.len()).collect();
            let shots = futures::future::join_all(
                pages
                    .iter_mut()
                    .zip(batch.iter())
                    .map(|(p, &f)| p.frame(browser, f, fast)),
            )
            .await;
            for shot in shots {
                let bytes = shot?;
                if stdin.write_all(&bytes).await.is_err() {
                    return Err(RenderError::Ffmpeg("ffmpeg exited early".into()));
                }
                next += 1;
                if let Some(p) = progress.as_mut() {
                    p((next - plan.start) as f64 / plan.count as f64);
                }
            }
        }
        Ok(())
    };
    let r = cancellable(cancel, frames).await;
    let r = match r {
        Ok(inner) => inner,
        Err(c) => Err(c),
    };
    if let Err(e) = r {
        // Kill and reap ffmpeg so the temp file is released before `with_temp_output` removes it.
        let _ = ff.kill().await;
        let tail = stderr_task.await.unwrap_or_default();
        return Err(match e {
            RenderError::Ffmpeg(m) => RenderError::Ffmpeg(format!("{m}: {}", tail_chars(&tail))),
            other => other,
        });
    }
    drop(stdin);
    let status = match cancellable(cancel, ff.wait()).await {
        Ok(s) => s?,
        Err(c) => {
            let _ = ff.kill().await;
            return Err(c);
        }
    };
    let tail = stderr_task.await.unwrap_or_default();
    if !status.success() {
        return Err(RenderError::Ffmpeg(format!(
            "ffmpeg exited with {}: {}",
            status
                .code()
                .map_or_else(|| "a signal".into(), |c| format!("code {c}")),
            tail_chars(&tail)
        )));
    }
    drop(guard);
    whole(&tmp, plan.count).await
}

fn tail_chars(s: &str) -> String {
    let chars: Vec<char> = s.trim().chars().collect();
    chars[chars.len().saturating_sub(2000)..].iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review minor: an HTML scene seeks forward through every frame, so a late first seek gets time for each.
    #[test]
    fn a_seek_gets_more_time_for_each_frame_it_catches_up() {
        assert_eq!(seek_timeout(None, 0), SEEK_TIMEOUT);
        assert_eq!(seek_timeout(Some(99), 100), SEEK_TIMEOUT + PER_FRAME);
        assert_eq!(seek_timeout(None, 9_000), SEEK_TIMEOUT + PER_FRAME * 9_000);
        // Going back (a page opened again starts over) never gets less than the base.
        assert_eq!(seek_timeout(Some(500), 10), SEEK_TIMEOUT + PER_FRAME * 10);
    }
}
