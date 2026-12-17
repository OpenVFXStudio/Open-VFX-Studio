//! One effect host page for one chain (stage 3 Task 7): opened in the render's browser, fed in lock-step over the
//! pump's WebSocket (per frame a text header `{"f","t","sf","props"}`, then `W·H·4` bytes of RGBA, rows top-down; the
//! host answers the same size, or `{"error","effect"}` with `effect` the chain index or null for the host itself).
//!
//! Errors name the effect (its project path) and the frame. The host has its own timeouts (a page that does not load
//! or answer a frame within the hold timeout and min(5 s, hold) more has failed); the worker waits a little longer for
//! each answer. When even that passes, the host itself has stopped: an effect page that never yields (a loop that
//! does not end) shares the host's thread (measured: the sandboxed pages run in the host's process). Then the worker
//! pauses that thread with the debugger (on from the start: it cannot be turned on while the thread is held) to see
//! which page's script holds it, stops that script (`Runtime.terminateExecution`) and closes the page: a render never
//! hangs on an effect, and the error names the page that held it, not the pages the held thread kept from answering.
//! After any error a worker draws nothing more.
use super::serve::{EFFECT_HOST_URL, effect_page_html, effect_page_url, host_html, page_config};
use super::transport::{MAX_FRAME_BYTES, Socket, Transport};
use super::{EffectChain, FrameMeta};
use crate::scene::sandbox::{Loads, Serve, sandbox_page, scene_path_of};
use crate::scene::{
    CancellationToken, RenderError, SceneBrowser, project_file_for, scene_runtime_path,
};
use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::page::NavigateParams;
use chromiumoxide::cdp::js_protocol::debugger::{
    EnableParams as DebuggerEnable, EventPaused, EventScriptParsed, PauseParams, ResumeParams,
    SetBreakpointsActiveParams,
};
use chromiumoxide::cdp::js_protocol::runtime::{
    ConsoleApiCalledType, EnableParams as RuntimeEnable, EvaluateParams, EventConsoleApiCalled,
    EventExceptionThrown, TerminateExecutionParams,
};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::AbortHandle;
use tokio_tungstenite::tungstenite::{Bytes, Message};

/// What the host page may take beyond its pages' timeouts to start: Chrome loading it and its scripts.
const START_GRACE: Duration = Duration::from_secs(5);
/// How long the worker gives the host's own (overdue) timer to name a page once the host runs again.
const NAME_WAIT: Duration = Duration::from_secs(3);
/// How long the host may take to answer a plain evaluation before it counts as stopped.
const ALIVE_WAIT: Duration = Duration::from_secs(1);
/// How long the debugger commands that find and stop a page holding the thread may take.
const COMMAND_WAIT: Duration = Duration::from_secs(3);

/// The host's own wait for a page: the hold timeout and min(5 s, hold) more (effect-host.ts, `waitMs`).
fn host_wait(hold: Duration) -> Duration {
    hold + hold.min(Duration::from_secs(5))
}

/// What the host answered for a frame.
enum Reply {
    Pixels(Bytes),
    Failed {
        effect: Option<usize>,
        message: String,
    },
}

/// Why a worker draws nothing more.
#[derive(Clone)]
struct Broken {
    path: String,
    frame: Option<i64>,
    message: String,
}

impl Broken {
    fn error(&self) -> RenderError {
        RenderError::Effect {
            path: self.path.clone(),
            frame: self.frame,
            message: self.message.clone(),
        }
    }
}

/// An effect host page running one chain; see the module docs. Dropping it closes the page.
pub struct EffectWorker {
    page: Option<Page>,
    socket: Option<Socket>,
    tasks: Vec<AbortHandle>,
    paths: Vec<String>,
    scripts: Scripts,
    frame_bytes: usize,
    hold: Duration,
    reply_timeout: Duration,
    cancel: Option<CancellationToken>,
    broken: Option<Broken>,
    console: Arc<Mutex<Vec<String>>>,
    loads: Loads,
}

/// Closes a page when dropped, unless disarmed.
struct PageGuard(Option<Page>);
impl Drop for PageGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            close_later(p);
        }
    }
}

fn close_later(p: Page) {
    if let Ok(rt) = tokio::runtime::Handle::try_current() {
        rt.spawn(async move {
            let _ = tokio::time::timeout(Duration::from_secs(5), p.close()).await;
        });
    }
}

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

/// The OVS scripts the worker serves: `effect-host.js`, `effect-runtime.js` and the scene libraries, next to the scene
/// runtime (`scene_runtime_path`).
async fn read_scripts() -> Result<(String, String, PathBuf), RenderError> {
    let runtime = tokio::task::spawn_blocking(scene_runtime_path)
        .await
        .map_err(|e| RenderError::Browser(format!("scene runtime lookup failed: {e}")))?;
    let read = |name: &'static str| {
        let file = runtime.with_file_name(name);
        async move {
            tokio::fs::read_to_string(&file)
                .await
                .map_err(|_| RenderError::MissingTool {
                    tool: name.into(),
                    hint: format!(
                        " at {} (run `pnpm --filter @ovs/scene build`)",
                        file.display()
                    ),
                })
        }
    };
    let host = read("effect-host.js").await?;
    let rt = read("effect-runtime.js").await?;
    Ok((host, rt, runtime.with_file_name("scene-libs")))
}

/// The page file of an effect's project path: the file itself, or a folder's `index.html`; with the path it is served
/// at. `None` when neither is a file inside the project. Blocking.
fn page_file(project_dir: &Path, rel: &str) -> Option<(String, PathBuf)> {
    if let Some(f) = project_file_for(project_dir, &effect_page_url(rel)) {
        return Some((rel.to_string(), f));
    }
    let index = format!("{}/index.html", rel.trim_end_matches('/'));
    project_file_for(project_dir, &effect_page_url(&index)).map(|f| (index, f))
}

fn console_text(ev: &EventConsoleApiCalled) -> String {
    ev.args
        .iter()
        .map(|a| match &a.value {
            Some(Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
            None => a.description.clone().unwrap_or_default(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl EffectWorker {
    /// Opens a host page for `chain` in `browser` (launched with `transport.addr()` allowed) and waits until it has
    /// connected to `transport`: every page of the chain has answered by then (a page that failed to load fails the
    /// first frame, naming it). `hold_timeout` is the pages' hold timeout (`HOLD_TIMEOUT_MS` in a render).
    #[allow(clippy::too_many_arguments)]
    pub async fn open(
        browser: &SceneBrowser,
        transport: &Transport,
        project_dir: &Path,
        chain: &EffectChain,
        w: u32,
        h: u32,
        fps: f64,
        hold_timeout: Duration,
        cancel: Option<&CancellationToken>,
    ) -> Result<EffectWorker, RenderError> {
        if chain.pages.is_empty() {
            return Err(RenderError::BadRequest(
                "an effect chain needs a page".into(),
            ));
        }
        let frame_bytes = w as usize * h as usize * 4;
        if w == 0 || h == 0 || w > 16384 || h > 16384 || frame_bytes > MAX_FRAME_BYTES {
            return Err(RenderError::BadRequest(format!(
                "an effect frame of {w}x{h} is not drawn (at most {MAX_FRAME_BYTES} bytes of RGBA)"
            )));
        }
        if !(fps.is_finite() && fps > 0.0) {
            return Err(RenderError::BadRequest(format!("bad fps {fps}")));
        }
        if hold_timeout.is_zero() {
            return Err(RenderError::BadRequest("the hold timeout is 0".into()));
        }
        if cancel.is_some_and(|c| c.is_cancelled()) {
            return Err(RenderError::Cancelled);
        }
        let (host_js, runtime_js, libs) = read_scripts().await?;
        let hold_ms = hold_timeout.as_millis() as u64;
        let config = page_config(w, h, fps, hold_ms);

        // Each page, read now (a missing or unreadable page names itself before Chrome is asked for anything).
        let mut pages: HashMap<String, Arc<String>> = HashMap::new();
        let mut effects = Vec::new();
        let paths: Vec<String> = chain.pages.iter().map(|(p, _)| p.clone()).collect();
        let mut served_at = Vec::new();
        for (path, header) in &chain.pages {
            let fail = |message: String| RenderError::Effect {
                path: path.clone(),
                frame: None,
                message,
            };
            let (dir, rel) = (project_dir.to_path_buf(), path.clone());
            let found = tokio::task::spawn_blocking(move || page_file(&dir, &rel))
                .await
                .ok()
                .flatten();
            let Some((served, file)) = found else {
                return Err(fail(
                    "the effect page is not in the project (no such file, or no index.html in its folder)".into(),
                ));
            };
            let bytes = tokio::fs::read(&file)
                .await
                .map_err(|e| fail(format!("the effect page cannot be read: {e}")))?;
            let text = String::from_utf8(bytes)
                .map_err(|_| fail("the effect page is not UTF-8 text".into()))?;
            let url = effect_page_url(&served);
            let key = scene_path_of(&url).expect("an effect page URL is under the scene origin");
            // A folder effect's scripts are its folder's files.
            let folder = (served != *path).then(|| key.trim_end_matches("index.html").to_string());
            served_at.push(Served {
                page: key.clone(),
                folder,
            });
            pages.insert(key, Arc::new(effect_page_html(&text, &runtime_js, &config)));
            effects.push(json!({"url": url, "specs": header.settings}));
        }

        let token = transport
            .new_token()
            .map_err(|e| RenderError::Browser(format!("cannot make the pump's token: {e}")))?;
        let host = json!({
            "w": w,
            "h": h,
            "fps": fps,
            "effects": effects,
            "input": "socket",
            "socketUrl": transport.url(&token),
            "holdTimeoutMs": hold_ms,
        });
        let html = Arc::new(host_html(&host_js, &host));

        let r = Self::start(
            browser,
            transport,
            project_dir,
            &token,
            html,
            pages,
            libs,
            paths,
            served_at,
            frame_bytes,
            hold_timeout,
            cancel,
        )
        .await;
        transport.forget(&token);
        r
    }

    #[allow(clippy::too_many_arguments)]
    async fn start(
        browser: &SceneBrowser,
        transport: &Transport,
        project_dir: &Path,
        token: &str,
        html: Arc<String>,
        pages: HashMap<String, Arc<String>>,
        libs: PathBuf,
        paths: Vec<String>,
        served: Vec<Served>,
        frame_bytes: usize,
        hold: Duration,
        cancel: Option<&CancellationToken>,
    ) -> Result<EffectWorker, RenderError> {
        let page = cancellable(cancel, browser.new_page()).await??;
        let mut guard = PageGuard(Some(page.clone()));
        let cdp = |what: &'static str| {
            move |e: chromiumoxide::error::CdpError| browser.err(format!("{what}: {e}"))
        };
        // What the host (and a page in its process) says on the console or throws: an explanation when it never
        // connects.
        let console: Arc<Mutex<Vec<String>>> = Arc::default();
        let mut said = page
            .event_listener::<EventConsoleApiCalled>()
            .await
            .map_err(cdp("cannot listen to the effect host"))?;
        let mut thrown = page
            .event_listener::<EventExceptionThrown>()
            .await
            .map_err(cdp("cannot listen to the effect host"))?;
        // Every script there is (the debugger tells), to say which page holds the host's thread.
        let mut parsed = page
            .event_listener::<EventScriptParsed>()
            .await
            .map_err(cdp("cannot listen to the effect host"))?;
        let scripts: Scripts = Arc::default();
        let log = console.clone();
        let known = scripts.clone();
        let pages_at = served;
        let listen = tokio::spawn(async move {
            let keep = |m: String| {
                if let Ok(mut l) = log.lock()
                    && l.len() < 20
                {
                    l.push(m);
                }
            };
            loop {
                tokio::select! {
                    Some(ev) = said.next() => {
                        if matches!(ev.r#type, ConsoleApiCalledType::Error | ConsoleApiCalledType::Warning) {
                            keep(console_text(&ev));
                        }
                    }
                    Some(ev) = thrown.next() => {
                        let d = &ev.exception_details;
                        keep(d.exception.as_ref().and_then(|e| e.description.clone()).unwrap_or_else(|| d.text.clone()));
                    }
                    Some(ev) = parsed.next() => {
                        if let Ok(mut k) = known.lock() {
                            k.insert(ev.script_id.inner().clone(), page_of(&pages_at, &ev.url));
                        }
                    }
                    else => break,
                }
            }
        });
        let mut tasks = vec![listen.abort_handle()];
        page.execute(RuntimeEnable::default())
            .await
            .map_err(cdp("cannot enable the runtime"))?;
        // The debugger is on from the start (it cannot be turned on while a page holds the thread), with breakpoints
        // off (a page's `debugger;` statement goes on): only `unfreeze` pauses it.
        // Scripts that are gone are not kept for the debugger (a page making code per frame would grow without end).
        let debugger = DebuggerEnable {
            max_scripts_cache_size: Some(0.0),
        };
        page.execute(debugger)
            .await
            .map_err(cdp("cannot enable the debugger"))?;
        page.execute(SetBreakpointsActiveParams::new(false))
            .await
            .map_err(cdp("cannot enable the debugger"))?;
        let loads = Loads::default();
        let serve = Serve {
            page_url: Arc::new(EFFECT_HOST_URL.to_string()),
            libs: Arc::new(libs),
            loads: loads.clone(),
            pages: Arc::new(pages),
        };
        tasks.push(
            sandbox_page(&page, project_dir, html, serve)
                .await?
                .abort_handle(),
        );

        let accept = transport.accept_for(token);
        tokio::pin!(accept);
        // Not waited for: the navigation ends with the host's load event, which waits for its effect pages, and one
        // that never yields never lets it come. The host's connection is what counts.
        let nav = {
            let page = page.clone();
            tokio::spawn(async move {
                page.execute(NavigateParams::new(EFFECT_HOST_URL))
                    .await
                    .err()
                    .map(|e| e.to_string())
            })
        };
        let paths_len = paths.len().max(1);
        let mut worker = EffectWorker {
            page: None,
            socket: None,
            tasks,
            paths,
            scripts,
            frame_bytes,
            hold,
            // The host fails a frame at its first page that does not answer in time; the pages before it may each
            // have taken almost that long.
            reply_timeout: host_wait(hold) * paths_len as u32 + hold.min(Duration::from_secs(5)),
            cancel: cancel.cloned(),
            broken: None,
            console,
            loads,
        };
        // The host connects once every page has answered or failed (it fails a page that does not answer in time).
        let wait = host_wait(hold) + START_GRACE;
        let first = cancellable(cancel, tokio::time::timeout(wait, &mut accept)).await?;
        let socket = match first {
            Ok(s) => s,
            Err(_) => {
                // The host's thread may be held by a page that never yields: name it, stop it, close the host.
                if !alive(&page).await
                    && let Some(i) = unfreeze(&page, &worker.scripts).await
                {
                    return Err(RenderError::Effect {
                        path: worker.paths[i].clone(),
                        frame: None,
                        message: format!(
                            "the effect page never yielded while it loaded (stopped after {:.1} s)",
                            wait.as_secs_f64()
                        ),
                    });
                }
                // Otherwise the host's own timers fail what did not answer and it connects late.
                cancellable(cancel, tokio::time::timeout(NAME_WAIT, &mut accept))
                    .await?
                    .ok()
                    .flatten()
            }
        };
        let Some(socket) = socket else {
            let nav = match nav.is_finished() {
                true => nav.await.ok().flatten(),
                false => {
                    nav.abort();
                    None
                }
            };
            if let Some(e) = nav {
                return Err(browser.err(format!("cannot open the effect host: {e}")));
            }
            let said = worker.said();
            return Err(RenderError::Effect {
                path: worker.everyone(),
                frame: None,
                message: format!(
                    "the effect host did not start within {:.1} s{said}",
                    wait.as_secs_f64()
                ),
            });
        };
        worker.tasks.push(nav.abort_handle());
        worker.socket = Some(socket);
        worker.page = guard.0.take();
        Ok(worker)
    }

    /// The project files the pages loaded themselves (besides their own page), as real paths.
    pub fn loads(&self) -> Vec<PathBuf> {
        self.loads
            .lock()
            .map(|l| l.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Draws one frame: `rgba` is the clip's picture at the frame size (`W·H·4`, rows top-down); `out` gets the
    /// chain's result the same way. An effect's failure is `RenderError::Effect` naming its path and `meta.frame`.
    pub async fn draw(
        &mut self,
        meta: &FrameMeta,
        rgba: &[u8],
        out: &mut Vec<u8>,
    ) -> Result<(), RenderError> {
        if let Some(b) = &self.broken {
            return Err(b.error());
        }
        if rgba.len() != self.frame_bytes {
            return Err(RenderError::BadRequest(format!(
                "an effect frame is {} bytes; this one was {}",
                self.frame_bytes,
                rgba.len()
            )));
        }
        if !(meta.time.is_finite() && meta.source_frame.is_finite()) {
            return Err(RenderError::BadRequest(format!(
                "frame {} has no finite time",
                meta.frame
            )));
        }
        let header =
            json!({"f": meta.frame, "t": meta.time, "sf": meta.source_frame, "props": meta.props});
        let pixels = Bytes::copy_from_slice(rgba);
        let Some(socket) = self.socket.as_mut() else {
            return Err(self.fail(None, Some(meta.frame), "the effect host is closed".into()));
        };
        let exchange = async {
            socket
                .feed(Message::text(header.to_string()))
                .await
                .map_err(|e| e.to_string())?;
            socket
                .send(Message::Binary(pixels))
                .await
                .map_err(|e| e.to_string())?;
            next_reply(socket).await
        };
        let cancel = self.cancel.clone();
        let r = cancellable(
            cancel.as_ref(),
            tokio::time::timeout(self.reply_timeout, exchange),
        )
        .await;
        let frame = Some(meta.frame);
        match r {
            Err(c) => {
                self.broken = Some(Broken {
                    path: self.everyone(),
                    frame,
                    message: "cancelled".into(),
                });
                self.close_page();
                Err(c)
            }
            Ok(Err(_)) => Err(self.stuck(meta.frame).await),
            Ok(Ok(Err(e))) => {
                Err(self.fail(None, frame, format!("the effect host's socket failed: {e}")))
            }
            Ok(Ok(Ok(Reply::Failed { effect, message }))) => Err(self.fail(effect, frame, message)),
            Ok(Ok(Ok(Reply::Pixels(b)))) => {
                if b.len() != self.frame_bytes {
                    return Err(self.fail(
                        None,
                        frame,
                        format!(
                            "the effect host answered {} bytes, not {}",
                            b.len(),
                            self.frame_bytes
                        ),
                    ));
                }
                out.clear();
                out.extend_from_slice(&b);
                Ok(())
            }
        }
    }

    /// Closes the host page.
    pub async fn close(mut self) {
        if let Some(p) = self.page.take() {
            let _ = tokio::time::timeout(Duration::from_secs(5), p.close()).await;
        }
    }

    /// The host did not answer in time: it may be held by a page that never yields. Name that page (the debugger
    /// says where the thread stands) and stop it; failing that, give the host's own (overdue) timer a moment to name
    /// the page. The host page is closed either way.
    async fn stuck(&mut self, frame: i64) -> RenderError {
        let waited = self.reply_timeout;
        let mut held_by = None;
        if let Some(p) = self.page.clone()
            && !alive(&p).await
        {
            held_by = unfreeze(&p, &self.scripts).await;
        }
        if let Some(i) = held_by {
            let message = format!(
                "the effect page never yielded at frame {frame} (stopped after {:.1} s)",
                waited.as_secs_f64()
            );
            return self.fail(Some(i), Some(frame), message);
        }
        let named = match self.socket.as_mut() {
            Some(s) => {
                tokio::time::timeout(NAME_WAIT.min(self.hold.max(ALIVE_WAIT)), next_reply(s))
                    .await
                    .ok()
                    .and_then(Result::ok)
            }
            None => None,
        };
        match named {
            Some(Reply::Failed { effect, message }) => self.fail(effect, Some(frame), message),
            _ => self.fail(
                None,
                Some(frame),
                format!(
                    "the effect host stopped answering for {:.1} s (an effect page may never yield){}",
                    waited.as_secs_f64(),
                    self.said()
                ),
            ),
        }
    }

    /// Breaks the worker with an error naming `effect` (its chain index; `None` the host: every page, or the one page),
    /// and closes the page.
    fn fail(&mut self, effect: Option<usize>, frame: Option<i64>, message: String) -> RenderError {
        let path = effect
            .and_then(|i| self.paths.get(i).cloned())
            .unwrap_or_else(|| self.everyone());
        let b = Broken {
            path,
            frame,
            message,
        };
        let e = b.error();
        self.broken = Some(b);
        self.close_page();
        e
    }

    /// The chain's paths, for a failure of the host itself.
    fn everyone(&self) -> String {
        self.paths.join(", ")
    }

    /// What the host said on its console, as a sentence to append.
    fn said(&self) -> String {
        let l = self.console.lock().map(|l| l.clone()).unwrap_or_default();
        if l.is_empty() {
            String::new()
        } else {
            format!("; the host said: {}", l.join(" | "))
        }
    }

    fn close_page(&mut self) {
        self.socket = None;
        if let Some(p) = self.page.take() {
            close_later(p);
        }
    }
}

impl Drop for EffectWorker {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
        self.close_page();
    }
}

/// Where a page of the chain is served: its decoded path under the scene origin, and a folder effect's folder
/// (`/effects/glow/`), whose scripts are the page's too.
#[derive(Clone)]
struct Served {
    page: String,
    folder: Option<String>,
}

/// The chain index of the page a script URL belongs to.
fn page_of(served: &[Served], url: &str) -> Option<usize> {
    let path = scene_path_of(url)?;
    served
        .iter()
        .position(|s| s.page == path || s.folder.as_deref().is_some_and(|f| path.starts_with(f)))
}

/// Each script id the debugger told of, and the page of the chain it belongs to (`None`: the host's, OVS's, made
/// at run time).
type Scripts = Arc<Mutex<HashMap<String, Option<usize>>>>;

/// The host's thread is held (it answers nothing): which page holds it (the debugger pauses the thread and reads the
/// scripts on its stack), then that script is stopped and the thread let go. The page's chain index when found.
async fn unfreeze(page: &Page, scripts: &Scripts) -> Option<usize> {
    let found = held_by(page, scripts).await;
    let _ = tokio::time::timeout(
        COMMAND_WAIT,
        page.execute(TerminateExecutionParams::default()),
    )
    .await;
    let _ = tokio::time::timeout(COMMAND_WAIT, page.execute(ResumeParams::default())).await;
    found
}

async fn held_by(page: &Page, scripts: &Scripts) -> Option<usize> {
    let mut paused = page.event_listener::<EventPaused>().await.ok()?;
    tokio::time::timeout(COMMAND_WAIT, page.execute(PauseParams::default()))
        .await
        .ok()?
        .ok()?;
    let stop = tokio::time::timeout(COMMAND_WAIT, paused.next())
        .await
        .ok()??;
    // The script that holds the thread may have just started: its `scriptParsed` can still be on its way to the
    // listener that notes it.
    for _ in 0..100 {
        let found = {
            let urls = scripts.lock().ok()?;
            let known = stop
                .call_frames
                .iter()
                .all(|f| urls.contains_key(f.location.script_id.inner()));
            let page = stop
                .call_frames
                .iter()
                .find_map(|f| urls.get(f.location.script_id.inner()).copied().flatten());
            (page, known)
        };
        match found {
            (Some(i), _) => return Some(i),
            (None, true) => return None,
            (None, false) => tokio::time::sleep(Duration::from_millis(10)).await,
        }
    }
    None
}

/// Whether the page's main thread answers a plain evaluation soon.
async fn alive(page: &Page) -> bool {
    let Ok(params) = EvaluateParams::builder()
        .expression("1")
        .return_by_value(true)
        .build()
    else {
        return false;
    };
    matches!(
        tokio::time::timeout(ALIVE_WAIT, page.execute(params)).await,
        Ok(Ok(_))
    )
}

/// The host's answer to the frame just sent.
async fn next_reply(socket: &mut Socket) -> Result<Reply, String> {
    loop {
        match socket.next().await {
            Some(Ok(Message::Binary(b))) => return Ok(Reply::Pixels(b)),
            Some(Ok(Message::Text(t))) => {
                let v: Value = serde_json::from_str(t.as_str())
                    .map_err(|_| format!("the effect host sent text that is not an error: {t}"))?;
                let message = v["error"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("the effect host failed: {t}"));
                let effect = v["effect"].as_u64().map(|i| i as usize);
                return Ok(Reply::Failed { effect, message });
            }
            Some(Ok(Message::Close(c))) => {
                return Err(match c {
                    Some(c) => format!(
                        "the effect host closed its socket ({}: {})",
                        c.code, c.reason
                    ),
                    None => "the effect host closed its socket".into(),
                });
            }
            Some(Ok(_)) => continue,
            Some(Err(e)) => return Err(e.to_string()),
            None => return Err("the effect host closed its socket".into()),
        }
    }
}

/// How many effect host pages render at once on this PC (one browser): the fewest of what each limit allows.
/// - Cores: a third of the logical cores (each page draws, and the pump decodes and encodes beside it).
/// - Frame size: 6 pages up to 1080p, 4 above (measured, one browser on the GPU: 1080p 15/28/40/46 frames a second
///   with 1/2/4/6 pages; 4K 3.9/6.9/9.8/11.3).
/// - Free memory: half of what is free now, less ~400 MB for the browser, at ~250 MB a 1080p page and ~600 MB a 4K
///   one.
///
/// `free_memory`: bytes free now, `None` when it could not be read (then at most 2). Always at least 1.
pub fn effect_pages_for(logical_cores: u32, free_memory: Option<u64>, w: u32, h: u32) -> u32 {
    const MB: f64 = 1_048_576.0;
    let p1080 = 1920.0 * 1080.0;
    let ratio = (w.max(1) as f64) * (h.max(1) as f64) / p1080;
    let by_cores = (logical_cores / 3).max(1);
    let by_size = if ratio <= 1.0 { 6 } else { 4 };
    // 250 MB at 1080p rising to 600 MB at 4K (4× the pixels), never under 125 MB.
    let per_page = ((250.0 + 350.0 * (ratio - 1.0) / 3.0).max(125.0)) * MB;
    let by_memory = match free_memory {
        Some(free) => ((free as f64 * 0.5 - 400.0 * MB).max(0.0) / per_page).floor() as u32,
        None => 2,
    };
    by_cores.min(by_size).min(by_memory).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    #[test]
    fn pages_follow_the_measured_limits() {
        // Plenty of everything: 6 at 1080p and below, 4 above.
        assert_eq!(effect_pages_for(32, Some(64 * GB), 1920, 1080), 6);
        assert_eq!(effect_pages_for(32, Some(64 * GB), 1280, 720), 6);
        assert_eq!(effect_pages_for(32, Some(64 * GB), 3840, 2160), 4);
        assert_eq!(effect_pages_for(32, Some(64 * GB), 2560, 1440), 4);
        // A third of the cores.
        assert_eq!(effect_pages_for(8, Some(64 * GB), 1920, 1080), 2);
        assert_eq!(effect_pages_for(2, Some(64 * GB), 1920, 1080), 1);
        // Memory: (4 GB / 2 − 400 MB) / 250 MB = 6.6 → 6; at 4K / 600 MB → 2.
        assert_eq!(effect_pages_for(32, Some(4 * GB), 1920, 1080), 6);
        assert_eq!(effect_pages_for(32, Some(4 * GB), 3840, 2160), 2);
        assert_eq!(effect_pages_for(32, Some(2 * GB), 1920, 1080), 2);
        // Never none; unknown memory: at most 2.
        assert_eq!(effect_pages_for(32, Some(0), 1920, 1080), 1);
        assert_eq!(effect_pages_for(0, Some(64 * GB), 1920, 1080), 1);
        assert_eq!(effect_pages_for(32, None, 1920, 1080), 2);
    }

    #[test]
    fn the_worker_waits_past_the_host() {
        assert_eq!(host_wait(Duration::from_secs(30)), Duration::from_secs(35));
        assert_eq!(host_wait(Duration::from_secs(2)), Duration::from_secs(4));
    }
}
