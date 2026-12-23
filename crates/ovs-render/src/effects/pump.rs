//! The pump (stage 3 Task 9): a span of a clip through its page effects, into the effect cache (`super::cache`).
//!
//! The clip's picture is decoded by the graph's own source part (`compose::graph::source_part`: its input, time map,
//! reversed intermediate, alpha decode and mask), so an effect sees exactly the frames a plain render shows, then fitted
//! into the frame (`scale` to contain, `pad` with transparency, RGBA) and read raw from ffmpeg's stdout. The source
//! part holds none of the layer's own `sendcmd` (its keyed transform and colour belong to the layer's chain, which the
//! graph applies when it places the span), so nothing in the pump's text runs on commands. Frames go to the effect
//! workers in turns (each in lock-step: one frame in flight; several workers are what makes it parallel) and their
//! results, in frame order, to an encoder's stdin: `utvideo` (`gbrap`, `.mkv`) when the result can be transparent (a
//! mask, a source with alpha, a picture that leaves margins in the frame, an effect whose header says `alpha`) or there
//! is no NVENC, else `h264_nvenc` at `-cq 16` (`.mp4`), as `speed_media` picks. Written through a temp file; a cancel or
//! a failure leaves nothing. Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages ("Calls made in this plan":
//! Decoding, Cache unit, Encoder, Workers; Task 9).
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use ovs_media::{TempDir, with_temp_output};
use ovs_project::AssetKind;
use ovs_project::effect_page::{EffectHeader, parse_effect_header};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::{Notify, OnceCell, mpsc};

use super::cache::{
    EffectFile, EffectKey, SpanInfo, covering, effect_key, effect_use_key, effects_dir, ext_of,
    page_hash, span_stem,
};
use super::steady::{Steadying, watched};
use super::worker::{page_file, read_scripts};
use super::{EffectChain, EffectWorker, FrameMeta, Transport};
use crate::compose::graph::{GraphOptions, Only, SourcePart, SpeedFiles, input_args, source_part};
use crate::compose::resolve::{Layer, LayerKind, LayerSource, Range};
use crate::compose::values::{layer_key_time, page_props_at_layer};
use crate::js::js_num;
use crate::scene::{
    CancellationToken, HOLD_TIMEOUT_MS, RenderError, SceneBrowser, file_stamp, sha,
};
use crate::speed_media::{bad, stamp};

/// What the pump's encoders are given: `h264_nvenc` at high quality, as the reversed intermediates.
const NVENC_ARGS: [&str; 10] = [
    "-c:v",
    "h264_nvenc",
    "-preset",
    "p5",
    "-rc",
    "vbr",
    "-cq",
    "16",
    "-b:v",
    "0",
];

/// The effect pages a render runs: one browser (launched when a span is first rendered, never for cache hits) with the
/// pump's listener in its proxy's allow list, and at most `budget` host pages in it ([`super::effect_pages_for`]). A
/// chain's workers are kept between spans (idle); a span that needs more pages than are free closes the least recently
/// used idle workers of other chains first, in the background (never waiting for Chrome to answer; at most `budget`
/// closes outstanding, past which it waits for earlier ones to end), and waits for a busy one to come back when every
/// page is busy. Closing the rig (or dropping it, which kills the browser) ends them all.
pub struct EffectRig {
    gpu: bool,
    hold: Duration,
    budget: usize,
    running: OnceCell<Running>,
    pool: Arc<std::sync::Mutex<Pool>>,
    /// Told when a page comes back or goes, or a close ends.
    freed: Arc<Notify>,
    /// Waited before each close of a page made to make room (a test's stand-in for Chrome answering it late).
    close_delay: std::sync::Mutex<Duration>,
    opened: AtomicUsize,
    drawn: AtomicU64,
}

/// An idle worker: its chain key, when it went idle, and the files its pages loaded with their stamps when they were
/// read (once one changes, the worker is closed rather than used).
struct Idle {
    key: String,
    worker: EffectWorker,
    at: u64,
    loads: Vec<(PathBuf, Option<String>)>,
}

impl Idle {
    fn fresh(&self) -> bool {
        self.loads.iter().all(|(p, s)| file_stamp(p) == *s)
    }
}

/// Idle workers, how many pages are open (idle and busy), and how many closes made to make room have not ended.
#[derive(Default)]
struct Pool {
    idle: Vec<Idle>,
    live: usize,
    closing: usize,
    tick: u64,
}

struct Running {
    transport: Transport,
    browser: SceneBrowser,
}

/// Workers out of the pool for one span. Dropped without [`EffectRig::give_back`] (a failure, a cancel), they are
/// closed and their pages freed: a worker that failed or was cancelled is never used again.
pub(crate) struct Lease<'a> {
    rig: &'a EffectRig,
    pub(crate) workers: Vec<EffectWorker>,
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let n = self.workers.len();
        self.workers.clear();
        if n > 0 {
            self.rig.lock().live -= n;
            self.rig.freed.notify_waiters();
        }
    }
}

/// Pages counted in the pool's `live` before they are open: freed again when dropped (a page that did not open, or a
/// caller dropped while the browser launches or the pages open), so the count never keeps pages that are not there.
struct Counted<'a> {
    rig: &'a EffectRig,
    n: usize,
}

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        if self.n > 0 {
            self.rig.lock().live -= self.n;
            self.rig.freed.notify_waiters();
        }
    }
}

impl EffectRig {
    /// WebGL on the GPU unless `OVS_SCENE_GPU=0`; the render's hold timeout; at most `budget` pages (at least one).
    pub fn new(budget: usize) -> Self {
        Self::with(
            crate::scene::scene_gpu(),
            Duration::from_millis(HOLD_TIMEOUT_MS),
            budget,
        )
    }

    /// `gpu: false` draws WebGL with SwiftShader (the same on every PC); `hold` is the pages' hold timeout.
    pub fn with(gpu: bool, hold: Duration, budget: usize) -> Self {
        EffectRig {
            gpu,
            hold,
            budget: budget.max(1),
            running: OnceCell::new(),
            pool: Arc::default(),
            freed: Arc::new(Notify::new()),
            close_delay: std::sync::Mutex::new(Duration::ZERO),
            opened: AtomicUsize::new(0),
            drawn: AtomicU64::new(0),
        }
    }

    /// Effect host pages opened so far.
    pub fn workers_opened(&self) -> usize {
        self.opened.load(Ordering::Relaxed)
    }

    /// Effect host pages open now (idle and busy); never above the budget.
    pub fn pages_open(&self) -> usize {
        self.lock().live
    }

    /// Closes of pages made to make room that have not ended yet (Chrome can answer one late).
    pub fn pages_closing(&self) -> usize {
        self.lock().closing
    }

    /// Waits `d` before each close of a page made to make room: a test's stand-in for Chrome answering it late.
    #[doc(hidden)]
    pub fn delay_closes(&self, d: Duration) {
        *self.close_delay.lock().unwrap_or_else(|p| p.into_inner()) = d;
    }

    /// How many pages the rig's Chrome has open, its first blank tab too (0 before it is launched).
    #[doc(hidden)]
    pub async fn chrome_pages(&self) -> usize {
        match self.running.get() {
            Some(r) => r.browser.page_count().await,
            None => 0,
        }
    }

    /// Frames drawn through effect pages so far.
    pub fn frames_drawn(&self) -> u64 {
        self.drawn.load(Ordering::Relaxed)
    }

    /// Whether the browser has been launched.
    pub fn launched(&self) -> bool {
        self.running.initialized()
    }

    /// Ends the browser, and its pages with it (`SceneBrowser::kill`): no page is closed one by one, nor Chrome asked to
    /// close. Chrome answered both late after a render with effect pages open (in the app, page closes of 5 s, the
    /// worker's timeout, and 1.5 s, then a graceful close near its 2 s + 2 s timeouts): a render sat idle 4 to 26 s
    /// between its effects stage and its chunks. The idle workers are dropped once the browser is gone, so their own
    /// close (`close_later`) has nothing left to wait for.
    pub async fn close(self) {
        let idle = std::mem::take(&mut self.lock().idle);
        if let Some(r) = self.running.into_inner() {
            r.browser.kill().await;
        }
        drop(idle);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Pool> {
        self.pool.lock().unwrap_or_else(|p| p.into_inner())
    }

    async fn running(&self, cancel: &CancellationToken) -> Result<&Running, RenderError> {
        let launch = self.running.get_or_try_init(|| async {
            let transport = Transport::bind()
                .await
                .map_err(|e| RenderError::Browser(format!("cannot open the pump's socket: {e}")))?;
            let browser = SceneBrowser::launch_with_allow(self.gpu, vec![transport.addr()]).await?;
            Ok::<_, RenderError>(Running { transport, browser })
        });
        tokio::select! {
            r = launch => r,
            () = cancel.cancelled() => Err(RenderError::Cancelled),
        }
    }

    /// Up to `n` workers for `chain` (`key` names it by its pages' paths and contents, the frame, scale and fps; not
    /// their settings, which come with each frame): its idle ones first, then new ones within the budget, closing the
    /// least recently used idle workers of other chains to make room. At least one; waits for a page when all are busy.
    #[allow(clippy::too_many_arguments)]
    async fn take(
        &self,
        key: &str,
        chain: &EffectChain,
        n: usize,
        project_dir: &Path,
        (w, h, scale): (u32, u32, f64),
        fps: f64,
        cancel: &CancellationToken,
    ) -> Result<Lease<'_>, RenderError> {
        let n = n.clamp(1, self.budget);
        let (mut lease, open) = loop {
            let waiting = self.freed.notified();
            let mut closed = vec![];
            let got = {
                let mut pool = self.lock();
                let mut got = vec![];
                // This chain's idle workers, the most recently used first; one whose pages' files changed goes.
                while got.len() < n {
                    let Some(i) = (0..pool.idle.len())
                        .filter(|&i| pool.idle[i].key == key)
                        .max_by_key(|&i| pool.idle[i].at)
                    else {
                        break;
                    };
                    let idle = pool.idle.swap_remove(i);
                    if idle.fresh() {
                        got.push(idle.worker);
                    } else {
                        closed.push(idle.worker);
                        pool.live -= 1;
                    }
                }
                // Room for the rest: other chains' idle workers go, least recently used first, while fewer closes than
                // the budget are outstanding (Chrome answering them late: past that, wait for earlier ones to end).
                let mut need = n - got.len();
                while pool.live + need > self.budget && pool.closing + closed.len() < self.budget {
                    let Some(i) = (0..pool.idle.len()).min_by_key(|&i| pool.idle[i].at) else {
                        break;
                    };
                    closed.push(pool.idle.swap_remove(i).worker);
                    pool.live -= 1;
                }
                need = need.min(self.budget - pool.live.min(self.budget));
                pool.closing += closed.len();
                if got.is_empty() && need == 0 {
                    None
                } else {
                    pool.live += need;
                    Some((got, need))
                }
            };
            // Closed in the background, never waited for: Chrome can answer a page's close late after drawing (5 s,
            // the worker's timeout, in the app). Each counts in `closing` until its close has ended.
            self.close_in_background(closed);
            match got {
                Some((got, need)) => {
                    break (
                        Lease {
                            rig: self,
                            workers: got,
                        },
                        need,
                    );
                }
                None => {
                    tokio::select! {
                        () = waiting => {}
                        () = cancel.cancelled() => return Err(RenderError::Cancelled),
                    }
                }
            }
        };
        if open == 0 {
            return Ok(lease);
        }
        // Counted already; each one that does not open is freed again, also when this is dropped meanwhile.
        let mut counted = Counted { rig: self, n: open };
        let r = self.running(cancel).await?;
        let opening = (0..open).map(|_| {
            EffectWorker::open(
                &r.browser,
                &r.transport,
                project_dir,
                chain,
                w,
                h,
                fps,
                scale,
                self.hold,
                Some(cancel),
            )
        });
        let opened = futures::future::join_all(opening).await;
        self.opened.fetch_add(opened.len(), Ordering::Relaxed);
        let mut failed = None;
        for o in opened {
            match o {
                // The lease counts it now (its drop frees it).
                Ok(wk) => {
                    lease.workers.push(wk);
                    counted.n -= 1;
                }
                Err(e) => failed = failed.or(Some(e)),
            }
        }
        drop(counted);
        if let Some(e) = failed {
            // The good ones go back for the next span; this one fails.
            self.give_back(key, lease);
            return Err(e);
        }
        Ok(lease)
    }

    /// Closes `workers` (counted in `closing` already) without waiting: each one's close runs on its own task, which
    /// takes it off `closing` and tells `freed` when it ends (answered, failed or timed out: `EffectWorker::close`). A
    /// close still running when the rig closes ends with the browser.
    fn close_in_background(&self, workers: Vec<EffectWorker>) {
        let delay = *self.close_delay.lock().unwrap_or_else(|p| p.into_inner());
        for w in workers {
            let (pool, freed) = (self.pool.clone(), self.freed.clone());
            tokio::spawn(async move {
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
                w.close().await;
                pool.lock().unwrap_or_else(|p| p.into_inner()).closing -= 1;
                freed.notify_waiters();
            });
        }
    }

    /// Workers that drew their span without a failure, back to the pool.
    fn give_back(&self, key: &str, mut lease: Lease<'_>) {
        let workers = std::mem::take(&mut lease.workers);
        let workers: Vec<Idle> = workers
            .into_iter()
            .map(|w| Idle {
                key: key.to_string(),
                loads: w.loads(),
                worker: w,
                at: 0,
            })
            .collect();
        {
            let mut pool = self.lock();
            pool.tick += 1;
            let t = pool.tick;
            pool.idle
                .extend(workers.into_iter().map(|i| Idle { at: t, ..i }));
        }
        self.freed.notify_waiters();
    }
}

/// Progress of one span, 0..1.
pub type SpanProgress = Box<dyn Fn(f64) + Send + Sync>;

/// One span of a clip to put through its page effects.
pub struct EffectSpanReq {
    /// The browser and workers to draw with.
    pub rig: Arc<EffectRig>,
    pub project_dir: PathBuf,
    /// The clip's whole layer (not cut by a render chunk): a video or image clip with page effects that are on.
    pub layer: Layer,
    /// The timeline frame of the clip's frame 0 for this use of it (the layer may start later: a nested sequence's
    /// window).
    pub clip_start: i64,
    /// Clip frames `[a, b)`, inside the layer.
    pub span: (i64, i64),
    pub fps: f64,
    /// The frame the pages draw: the project size, or smaller in a render to a smaller output
    /// (`super::effect_draw_size`).
    pub w: u32,
    pub h: u32,
    /// Drawn pixels per project pixel (`super::draw_scale`): 1 at the project size. Pages read it as `ovs_scale`.
    pub scale: f64,
    pub use_proxies: bool,
    /// As [`GraphOptions::speed_files`]: a reversed clip's intermediates, by item id.
    pub speed_files: HashMap<String, SpeedFiles>,
    /// As [`GraphOptions::alpha_files`].
    pub alpha_files: HashSet<String>,
    /// As [`GraphOptions::readings`].
    pub readings: HashMap<String, crate::compose::matrix::Reading>,
    /// Workers to draw with at once ([`super::effect_pages_for`]); at least one.
    pub pages: usize,
    pub cancel: CancellationToken,
    pub progress: Option<SpanProgress>,
}

impl EffectSpanReq {
    /// The same span again, on the same rig, without its progress callback (the caller sets one): a span Chrome failed
    /// on is drawn again from it in a fresh Chrome.
    pub fn again(&self) -> EffectSpanReq {
        EffectSpanReq {
            rig: self.rig.clone(),
            project_dir: self.project_dir.clone(),
            layer: self.layer.clone(),
            clip_start: self.clip_start,
            span: self.span,
            fps: self.fps,
            w: self.w,
            h: self.h,
            scale: self.scale,
            use_proxies: self.use_proxies,
            speed_files: self.speed_files.clone(),
            alpha_files: self.alpha_files.clone(),
            readings: self.readings.clone(),
            pages: self.pages,
            cancel: self.cancel.clone(),
            progress: None,
        }
    }
}

/// What a span needs worked out before it is looked up or made.
struct SpanPlan {
    key: String,
    /// The key every draw size of these frames shares (`super::cache::effect_use_key`).
    use_key: String,
    encoder: &'static str,
    picture: (f64, f64),
    chain: EffectChain,
    /// The workers' pool key: the pages' paths and contents, the frame size and fps.
    chain_key: String,
    /// The decode's options (range: the span on the timeline).
    options: GraphOptions,
}

fn file_source(l: &Layer) -> Result<(), RenderError> {
    match &l.source {
        LayerSource::File { asset_kind, .. }
            if l.kind == LayerKind::Video
                && matches!(asset_kind, AssetKind::Video | AssetKind::Image) =>
        {
            Ok(())
        }
        _ => Err(bad(format!(
            "page effects go on video and image clips only, not {}",
            l.item_id
        ))),
    }
}

/// What the span cache's key says about the read. "in-time-1": made with `KEEP_FILTERS`; a span from before may show
/// frames out of time where its source changes part-way.
fn part_text(sp: &SourcePart) -> String {
    let inputs: Vec<String> = sp.inputs.iter().map(|g| g.join("\u{1f}")).collect();
    format!(
        "in-time-1\n{}\n{}\n[{}]{}",
        inputs.join("\u{1e}"),
        sp.filters.join(";"),
        sp.label,
        sp.chain.join(",")
    )
}

/// A probe's answer: the picture's width and height as it plays, and whether it carries transparency.
type Picture = (u32, u32, bool);

/// Probes made, by file and its stamp.
type Probes = HashMap<(String, Option<String>), Picture>;

/// Probes already made: a frame preview asks for a span per frame, and the probe is the same.
static PROBES: std::sync::Mutex<Option<Probes>> = std::sync::Mutex::new(None);

/// [`probe_file`], remembered while the file is unchanged (at most 256 files; the oldest are forgotten together).
pub(super) async fn probe_picture(file: &str) -> Result<(u32, u32, bool), RenderError> {
    let f = file.to_string();
    let stamp = tokio::task::spawn_blocking(move || file_stamp(Path::new(&f)))
        .await
        .ok()
        .flatten();
    let key = (file.to_string(), stamp);
    let lock = || PROBES.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(p) = lock().as_ref().and_then(|m| m.get(&key)) {
        return Ok(*p);
    }
    let p = probe_file(file).await?;
    let mut g = lock();
    let m = g.get_or_insert_with(HashMap::new);
    if m.len() >= 256 {
        m.clear();
    }
    m.insert(key, p);
    Ok(p)
}

/// The picture of the first video stream of `file` as it plays (a quarter or three quarters turned: its sides
/// swapped), and whether it carries transparency.
async fn probe_file(file: &str) -> Result<(u32, u32, bool), RenderError> {
    let args: Vec<OsString> = [
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_streams",
        "-print_format",
        "json",
        file,
    ]
    .map(OsString::from)
    .to_vec();
    let out = ovs_media::run(&ovs_media::ffprobe_path()?, &args, Default::default()).await?;
    let v: Value = serde_json::from_str(&out.stdout)
        .map_err(|e| RenderError::Ffmpeg(format!("cannot read the probe of {file}: {e}")))?;
    let s = &v["streams"][0];
    let (Some(w), Some(h)) = (s["width"].as_u64(), s["height"].as_u64()) else {
        return Err(RenderError::Ffmpeg(format!("{file} has no picture")));
    };
    let num = |v: &Value| match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    };
    let side = s["side_data_list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| num(&d["rotation"]));
    let tags = s["tags"].as_object();
    let tag = tags
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.eq_ignore_ascii_case("rotate"))
        .filter_map(|(_, t)| num(t));
    let turned = side
        .chain(tag)
        .any(|deg| (deg.round() as i64).rem_euclid(180) == 90);
    let fmt = s["pix_fmt"].as_str().unwrap_or("");
    let alpha = tags.is_some_and(|t| {
        t.iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("alpha_mode") && v == "1")
    }) || ["yuva", "rgba", "bgra", "argb", "abgr", "gbrap", "ya"]
        .iter()
        .any(|p| fmt.starts_with(p));
    let (w, h) = (w as u32, h as u32);
    Ok(if turned { (h, w, alpha) } else { (w, h, alpha) })
}

/// Where a `pw`×`ph` picture lands in a `w`×`h` frame, `[x, y, width, height]` in the frame's pixels: fitted whole and
/// centred as the pump's `scale=…:force_original_aspect_ratio=decrease,pad=…:(ow-iw)/2:(oh-ih)/2` puts it (each side
/// rounded to the nearest pixel, never past the frame; the margin before it rounded down). The preview's host fits a
/// picture the same way (`pictureRect` in `@ovs/scene`), and pages get it as `ovs_picture` (`ovs.picture`); both
/// follow `conformance/effects/picture.json`.
pub fn picture_rect((pw, ph): (u32, u32), w: u32, h: u32) -> [u32; 4] {
    let (pw, ph, w64, h64) = (
        u64::from(pw.max(1)),
        u64::from(ph.max(1)),
        u64::from(w),
        u64::from(h),
    );
    let fit_w = ((h64 * pw + ph / 2) / ph).min(w64) as u32;
    let fit_h = ((w64 * ph + pw / 2) / pw).min(h64) as u32;
    [(w - fit_w) / 2, (h - fit_h) / 2, fit_w, fit_h]
}

/// Whether a `pw`×`ph` picture fitted inside `w`×`h` ([`picture_rect`]) leaves part of the frame uncovered.
pub(crate) fn leaves_margins(picture: (u32, u32), w: u32, h: u32) -> bool {
    let [_, _, fit_w, fit_h] = picture_rect(picture, w, h);
    fit_w < w || fit_h < h
}

/// The page file's header for `path`, or an error naming it.
async fn header_of(project_dir: &Path, path: &str) -> Result<EffectHeader, RenderError> {
    let fail = |message: String| RenderError::Effect {
        path: path.to_string(),
        frame: None,
        message,
    };
    if !ovs_project::schema::is_effect_path(path) {
        return Err(fail(ovs_project::schema::EFFECT_PATH_MESSAGE.into()));
    }
    let (dir, rel) = (project_dir.to_path_buf(), path.to_string());
    let found = tokio::task::spawn_blocking(move || page_file(&dir, &rel))
        .await
        .ok()
        .flatten();
    let Some((_, file)) = found else {
        return Err(fail(
            "the effect page is not in the project (no such file, or no index.html in its folder)"
                .into(),
        ));
    };
    let text = tokio::fs::read_to_string(&file)
        .await
        .map_err(|e| fail(format!("the effect page cannot be read: {e}")))?;
    parse_effect_header(&text).map_err(fail)
}

/// What every page runs in, for the key: the OVS version (the host's config, the Chrome it ships with), the host and
/// runtime scripts and the scene libraries pages may import (each file's path and contents).
async fn runtime_stamp() -> Result<String, RenderError> {
    // Remembered while the host and runtime scripts and every file of the libraries folder keep their stamps (the
    // list of the files and each one's size and time): hashing the libraries reads them whole.
    let runtime_js = tokio::task::spawn_blocking(crate::scene::scene_runtime_path)
        .await
        .map_err(|e| RenderError::Io(std::io::Error::other(e)))?;
    let seen = {
        let r = runtime_js.clone();
        tokio::task::spawn_blocking(move || {
            let mut seen: Vec<(String, Option<String>)> = ["effect-host.js", "effect-runtime.js"]
                .map(|n| (n.to_string(), file_stamp(&r.with_file_name(n))))
                .to_vec();
            listing(&r.with_file_name("scene-libs"), "scene-libs", &mut seen);
            seen
        })
        .await
        .map_err(|e| RenderError::Io(std::io::Error::other(e)))?
    };
    let lock = || RUNTIME.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((s, stamp)) = lock().as_ref()
        && *s == seen
    {
        return Ok(stamp.clone());
    }
    let stamp = runtime_stamp_now().await?;
    *lock() = Some((seen, stamp.clone()));
    Ok(stamp)
}

/// Every file under `dir` (its path from `prefix`, sorted) with its stamp. Links are not followed. Blocking.
fn listing(dir: &Path, prefix: &str, out: &mut Vec<(String, Option<String>)>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let rel = format!("{prefix}/{}", e.file_name().to_string_lossy());
        match e.file_type() {
            Ok(t) if t.is_dir() => listing(&e.path(), &rel, out),
            Ok(t) if t.is_file() => out.push((rel, file_stamp(&e.path()))),
            _ => {}
        }
    }
}

/// What a runtime stamp is made from: each file's path and stamp.
type RuntimeFiles = Vec<(String, Option<String>)>;

/// The last [`runtime_stamp`] with the stamps of the files it was made from.
static RUNTIME: std::sync::Mutex<Option<(RuntimeFiles, String)>> = std::sync::Mutex::new(None);

async fn runtime_stamp_now() -> Result<String, RenderError> {
    let (host, runtime, libs) = read_scripts().await?;
    let libs = tokio::task::spawn_blocking(move || {
        let mut h = Vec::new();
        if libs.is_dir() {
            h.push(page_hash(&libs, "").map_err(|e| {
                RenderError::Io(std::io::Error::new(
                    e.kind(),
                    format!(
                        "the scene libraries at {} cannot be read: {e}",
                        libs.display()
                    ),
                ))
            })?);
        }
        Ok::<_, RenderError>(h.concat())
    })
    .await
    .map_err(|e| RenderError::Io(std::io::Error::other(e)))??;
    Ok(sha(&[
        env!("CARGO_PKG_VERSION").as_bytes(),
        host.as_bytes(),
        runtime.as_bytes(),
        libs.as_bytes(),
    ]))
}

/// The decode's options for `req` over `range` of the timeline.
fn graph_options(req: &EffectSpanReq, range: Range) -> GraphOptions {
    GraphOptions {
        fps: req.fps,
        width: f64::from(req.w),
        height: f64::from(req.h),
        range,
        use_proxies: req.use_proxies,
        scene_files: HashMap::new(),
        project_width: None,
        project_height: None,
        sample_rate: None,
        font_file: None,
        only: Some(Only::Video),
        alpha_files: req.alpha_files.clone(),
        speed_files: req.speed_files.clone(),
        speed_sounds: HashMap::new(),
        effect_files: HashMap::new(),
        readings: req.readings.clone(),
        ducking: Default::default(),
        lut_files: HashMap::new(),
        caption_files: HashMap::new(),
    }
}

/// What the spans of `req` depend on at any size they are drawn at: an [`EffectKey`] whose encoder is still to be set
/// (size and scale `req`'s), and the file the clip's picture is read from. `hashes` holds the page hashes read so far,
/// by path, so a caller that asks for many uses reads each page once.
async fn key_base(
    req: &EffectSpanReq,
    hashes: &mut HashMap<String, String>,
) -> Result<(EffectKey, String), RenderError> {
    let l = &req.layer;
    file_source(l)?;
    if !l.made_first() {
        return Err(bad(format!(
            "the clip {} has no page effect that is on",
            l.item_id
        )));
    }
    let (a, b) = req.span;
    if !(a < b && l.start <= req.clip_start + a && req.clip_start + b <= l.end) {
        return Err(bad(format!(
            "clip frames {a}..{b} from {} are not inside the clip's layer ({}..{})",
            req.clip_start, l.start, l.end
        )));
    }
    if !(req.fps.is_finite() && req.fps > 0.0) || req.w == 0 || req.h == 0 {
        return Err(bad(format!(
            "an effect span needs a frame and fps, not {}x{} at {}",
            req.w, req.h, req.fps
        )));
    }
    if !(req.scale.is_finite() && req.scale > 0.0 && req.scale <= 1.0) {
        return Err(bad(format!(
            "an effect span is drawn at a scale above 0 and at most 1, not {}",
            req.scale
        )));
    }
    // The whole layer's source part: what every span of it is decoded by (the key holds no span). It does not depend
    // on the size the pages draw at.
    let whole = source_part(
        l,
        &graph_options(
            req,
            Range {
                start: l.start,
                end: l.end,
            },
        ),
        0,
        0,
        l.end - l.start,
    )
    .map_err(|e| bad(e.to_string()))?;
    // The clip's own files: its source (or proxy) and mask. Not the reversed intermediates it may be read from: their
    // names are hashes of the source's stamp already (in the source part's text), and a render that finds one in the
    // cache touches it, which must not make every span of the clip new.
    let LayerSource::File { file, proxy, .. } = &l.source else {
        unreachable!("file_source checked it")
    };
    let picture_file = match proxy {
        Some(p) if req.use_proxies && !p.is_empty() => p,
        _ => file,
    };
    let own: Vec<&String> = std::iter::once(picture_file)
        .chain(l.mask.as_ref().map(|m| &m.file))
        .collect();
    let mut stamps = vec![];
    for f in own {
        stamps.push(stamp(Path::new(f)).map_err(|e| {
            RenderError::Io(std::io::Error::new(
                e.kind(),
                format!("the clip's media {f} cannot be read: {e}"),
            ))
        })?);
    }
    // Only what the frames depend on: the source, the file the picture is read from, where the layer starts in it,
    // its kind, time map, mask and window against the clip's first frame (not its asset id, sound or an unused proxy).
    let LayerSource::File {
        in_sec, asset_kind, ..
    } = &l.source
    else {
        unreachable!("file_source checked it")
    };
    let mut clip = json!({
        "file": file,
        "picture": picture_file,
        "inSec": in_sec,
        "kind": asset_kind,
        "speed": l.speed,
        "mask": l.mask.as_ref().map(|m| json!({
            "file": m.file,
            "fromSec": m.from_sec,
            "toSec": m.to_sec,
            "invert": m.invert,
            "feather": m.feather,
            "grow": m.grow,
        })),
        "from": l.start - req.clip_start,
        "to": l.end - req.clip_start,
    });
    // Only when there is one, so every other clip keeps its spans.
    if let Some(c) = &l.chroma {
        clip["chroma"] = json!(c);
    }
    // How it is steadied, which is measured on the file itself also where a proxy is shown.
    if let Some(s) = &l.steady {
        clip["steady"] = json!({ "way": 2, "set": s, "of": stamp(Path::new(file))? });
    }
    // What the transition page of this part is told, besides its settings.
    if let Some(c) = l.cut.as_ref().filter(|c| c.is_page()) {
        clip["cut"] = json!({
            "side": c.side,
            "from": c.start - req.clip_start,
            "to": c.end - req.clip_start,
        });
    }
    let clip = clip.to_string();
    let mut pages = vec![];
    for p in &l.pages {
        let hash = match hashes.get(&p.effect) {
            Some(h) => h.clone(),
            None => {
                let (dir, rel) = (req.project_dir.clone(), p.effect.clone());
                let h = tokio::task::spawn_blocking(move || page_hash(&dir, &rel))
                    .await
                    .map_err(|e| RenderError::Io(std::io::Error::other(e)))?
                    .map_err(|e| RenderError::Effect {
                        path: p.effect.clone(),
                        frame: None,
                        message: format!("the effect page cannot be read: {e}"),
                    })?;
                hashes.insert(p.effect.clone(), h.clone());
                h
            }
        };
        let settings = serde_json::to_string(&p.settings).unwrap_or_default();
        pages.push((p.effect.clone(), hash, settings));
    }
    let key = EffectKey {
        stamps,
        source_part: part_text(&whole),
        clip,
        pages,
        // Without a page nothing of the runtime draws.
        runtime: if l.pages.is_empty() {
            String::new()
        } else {
            runtime_stamp().await?
        },
        fps: req.fps,
        size: (req.w, req.h),
        scale: req.scale,
        encoder: String::new(),
    };
    Ok((key, picture_file.clone()))
}

async fn plan(req: &EffectSpanReq) -> Result<SpanPlan, RenderError> {
    let l = &req.layer;
    let (mut key, picture_file) = key_base(req, &mut HashMap::new()).await?;
    let mut chain = vec![];
    for p in &l.pages {
        chain.push((
            p.effect.clone(),
            header_of(&req.project_dir, &p.effect).await?,
        ));
    }
    // The clip's own picture (its source or proxy), not the file the span is decoded from: a reversed clip's
    // intermediate may not be made yet (a frame preview never makes it; a render makes it after this check).
    let (pw, ph, alpha) = probe_picture(&picture_file).await?;
    let transparent = l.mask.is_some()
        || l.chroma.is_some()
        || alpha
        || leaves_margins((pw, ph), req.w, req.h)
        || chain.iter().any(|(_, h)| h.alpha)
        || l.cut.as_ref().is_some_and(|c| c.is_page());
    let nvenc = !transparent
        && ovs_media::detect_encoders()
            .await?
            .available
            .iter()
            .any(|e| e == "h264_nvenc");
    let encoder = if nvenc { "h264_nvenc" } else { "utvideo" };
    key.encoder = encoder.into();
    let paths: Vec<(&String, &String)> = key.pages.iter().map(|(p, h, _)| (p, h)).collect();
    let chain_key = sha(&[
        serde_json::to_string(&paths).unwrap_or_default().as_bytes(),
        key.runtime.as_bytes(),
        format!(
            "{}x{}@{}x{}",
            req.w,
            req.h,
            js_num(req.fps),
            js_num(req.scale)
        )
        .as_bytes(),
    ]);
    let (a, b) = req.span;
    Ok(SpanPlan {
        key: effect_key(&key),
        use_key: effect_use_key(&key),
        encoder,
        picture: (f64::from(pw), f64::from(ph)),
        chain: EffectChain { pages: chain },
        chain_key,
        options: graph_options(
            req,
            Range {
                start: req.clip_start + a,
                end: req.clip_start + b,
            },
        ),
    })
}

/// The key the spans of `req` drawn at any size share ([`super::cache::effect_use_key`]): what pruning counts them in
/// use by. Neither probes the clip nor reads a page's header; `hashes` holds the page hashes read so far, by path (each
/// page is read once however many uses ask).
pub(crate) async fn effect_use_key_of(
    req: &EffectSpanReq,
    hashes: &mut HashMap<String, String>,
) -> Result<String, RenderError> {
    Ok(effect_use_key(&key_base(req, hashes).await?.0))
}

/// The cache key the span of `req` is kept under (no browser is needed): with [`super::prune_effect_cache`], what
/// the clips still on a sequence use.
pub async fn effect_span_key(req: &EffectSpanReq) -> Result<String, RenderError> {
    Ok(plan(req).await?.key)
}

/// The clip frames `req.span` after the clip's page effects: from the cache when a cached span holds them, else
/// rendered into it (see the module docs). An effect's failure is [`RenderError::Effect`] naming its path and the
/// clip frame; cancelling ([`RenderError::Cancelled`]) or failing leaves no file behind.
pub async fn effect_span(req: EffectSpanReq) -> Result<EffectFile, RenderError> {
    if req.cancel.is_cancelled() {
        return Err(RenderError::Cancelled);
    }
    let plan = plan(&req).await?;
    let dir = effects_dir(&req.project_dir);
    let report = |f: f64| {
        if let Some(p) = &req.progress {
            p(f);
        }
    };
    let stem = span_stem(&plan.key, req.span);
    let dest = dir.join(format!("{stem}.{}", ext_of(plan.encoder)));
    let json_file = dir.join(format!("{stem}.json"));
    {
        let (d, k, span, cs) = (dir.clone(), plan.key.clone(), req.span, req.clip_start);
        let (stale_video, stale_json) = (dest.clone(), json_file.clone());
        let hit = tokio::task::spawn_blocking(move || {
            let hit = covering(&d, &k, span, cs);
            if hit.is_none() {
                // A span of this very name that `covering` refused (a file its pages loaded changed since) goes
                // first, so nothing below can take it for the new one.
                let _ = std::fs::remove_file(&stale_json);
                let _ = std::fs::remove_file(&stale_video);
            }
            hit
        })
        .await
        .map_err(|e| RenderError::Io(std::io::Error::other(e)))?;
        if let Some(hit) = hit {
            report(1.0);
            return Ok(hit);
        }
    }
    tokio::fs::create_dir_all(&dir).await?;
    let frames = (req.span.1 - req.span.0) as usize;
    // A clip that is only steadied needs no page.
    let mut lease = if req.layer.pages.is_empty() {
        None
    } else {
        let pages = req.pages.clamp(1, frames.max(1));
        let size = (req.w, req.h, req.scale);
        Some(
            (req.rig)
                .take(
                    &plan.chain_key,
                    &plan.chain,
                    pages,
                    &req.project_dir,
                    size,
                    req.fps,
                    &req.cancel,
                )
                .await?,
        )
    };
    let work = TempDir::new_in(&dir, "pump").await?;
    let made = with_temp_output(&dest, |tmp| {
        let workers = lease.as_mut().map(|l| &mut l.workers[..]);
        pump(
            &req,
            &plan,
            workers.unwrap_or_default(),
            work.path(),
            tmp,
            &report,
        )
    })
    .await;
    drop(work);
    if let Err(e) = made {
        // The lease goes with its workers (a failed or cancelled worker is never used again). Another caller that
        // made the same span meanwhile (its `.json` is written last) is a hit; any other file of the name is not.
        drop(lease);
        let (d, k, span, cs) = (dir.clone(), plan.key.clone(), req.span, req.clip_start);
        let other = tokio::task::spawn_blocking(move || covering(&d, &k, span, cs))
            .await
            .ok()
            .flatten()
            .filter(|f| Path::new(&f.file) == dest);
        return other.ok_or(e);
    }
    // The pages' own loads, as project paths with their stamps from when they were read, so a file changed since (also
    // while this span was drawn) is a new span.
    let loaded: Vec<(PathBuf, Option<String>)> = (lease.iter())
        .flat_map(|l| &l.workers)
        .flat_map(EffectWorker::loads)
        .collect();
    let project_dir = req.project_dir.clone();
    let mut loads = tokio::task::spawn_blocking(move || {
        let project = std::fs::canonicalize(&project_dir)
            .map(ovs_media::platform::strip_verbatim)
            .unwrap_or(project_dir);
        loaded
            .into_iter()
            .map(|(p, stamp)| {
                let rel = p.strip_prefix(&project).map_or_else(
                    |_| p.to_string_lossy().into_owned(),
                    |r| r.to_string_lossy().replace('\\', "/"),
                );
                (rel, stamp)
            })
            .collect::<Vec<(String, Option<String>)>>()
    })
    .await
    .map_err(|e| RenderError::Io(std::io::Error::other(e)))?;
    loads.sort();
    loads.dedup();
    if let Some(lease) = lease {
        req.rig.give_back(&plan.chain_key, lease);
    }
    let info = SpanInfo {
        first: req.span.0,
        end: req.span.1,
        picture: plan.picture,
        encoder: plan.encoder.into(),
        loads,
        use_key: Some(plan.use_key.clone()),
    };
    let text = serde_json::to_vec_pretty(&info).map_err(std::io::Error::other)?;
    with_temp_output(&json_file, |tmp| async move {
        tokio::fs::write(tmp, text).await?;
        Ok::<(), RenderError>(())
    })
    .await?;
    report(1.0);
    Ok(EffectFile {
        file: dest.to_string_lossy().into_owned(),
        first: req.span.0,
        picture: plan.picture,
        clip_start: req.clip_start,
    })
}

pub(super) fn spawn(
    ffmpeg: &Path,
    args: &[OsString],
    stdin: Stdio,
    stdout: Stdio,
) -> Result<Child, RenderError> {
    let mut cmd = Command::new(ffmpeg);
    cmd.args(args)
        .stdin(stdin)
        .stdout(stdout)
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(ovs_media::platform::CREATE_NO_WINDOW);
    let child =
        (cmd.spawn()).map_err(|e| RenderError::Ffmpeg(format!("cannot start ffmpeg: {e}")))?;
    ovs_media::started::note(ffmpeg, child.id());
    Ok(child)
}

/// A task aborted when dropped.
pub(super) struct Task<T>(tokio::task::JoinHandle<T>);
impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Reads all of a child's stderr (its error, if it fails).
pub(super) fn stderr_of(child: &mut Child) -> Task<String> {
    let err = child.stderr.take();
    Task(tokio::spawn(async move {
        let mut s = String::new();
        if let Some(mut e) = err {
            let mut b = vec![];
            let _ = e.read_to_end(&mut b).await;
            s = String::from_utf8_lossy(&b).trim().to_string();
        }
        s
    }))
}

pub(super) async fn finished(
    mut child: Child,
    err: Task<String>,
    what: &str,
) -> Result<(), RenderError> {
    let status = child.wait().await?;
    if status.success() {
        return Ok(());
    }
    let mut err = err;
    let said = (&mut err.0).await.unwrap_or_default();
    Err(RenderError::Ffmpeg(format!(
        "{what} failed ({status}): {said}"
    )))
}

/// Decodes the span, draws it through `workers` and encodes the result into `out`.
async fn pump(
    req: &EffectSpanReq,
    plan: &SpanPlan,
    workers: &mut [EffectWorker],
    work: &Path,
    out: PathBuf,
    report: &(dyn Fn(f64) + Sync),
) -> Result<(), RenderError> {
    let ffmpeg = tokio::task::spawn_blocking(ovs_media::ffmpeg_path)
        .await
        .map_err(|e| RenderError::Io(std::io::Error::other(e)))??;
    let (w, h, fps) = (req.w, req.h, req.fps);
    let frames = (req.span.1 - req.span.0) as usize;
    let frame_bytes = w as usize * h as usize * 4;
    let l = &req.layer;
    // Where the clip's own picture lies in the frame (as the `scale`/`pad` below put it): the pages' `ovs_picture`.
    let picture = picture_rect((plan.picture.0 as u32, plan.picture.1 as u32), w, h);
    // Measuring how it shakes is the first third of the work, when it is not known yet.
    let measured = Arc::new(AtomicU64::new(0));
    let heard: ovs_media::track::Progress = {
        let m = measured.clone();
        Arc::new(move |f| m.store((f * 1000.0) as u64, Ordering::Relaxed))
    };
    let steadying = {
        let from = req.clip_start + req.span.0 - l.start;
        let find = Steadying::of(
            l,
            &req.project_dir,
            (from, frames as i64),
            fps,
            plan.picture,
            picture,
            w,
            (req.speed_files.get(&l.item_id)).is_some_and(|f| f.smooth.is_some()),
            &req.cancel,
            Some(heard),
        );
        let tell = || report(measured.load(Ordering::Relaxed) as f64 / 3000.0);
        watched(find, tell).await?
    };
    let before = if measured.load(Ordering::Relaxed) > 0 {
        1.0 / 3.0
    } else {
        0.0
    };
    // The span starts the decode's range, inside the layer (`plan` checked): output frames 0..frames.
    let sp = source_part(l, &plan.options, 0, 0, frames as i64).map_err(|e| bad(e.to_string()))?;
    let mut chain = sp.chain.clone();
    chain.push(format!(
        "scale=w={w}:h={h}:force_original_aspect_ratio=decrease"
    ));
    chain.push(format!("pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black@0"));
    chain.push("format=rgba".into());
    let mut graph = sp.filters.clone();
    graph.push(format!("[{}]{}[fx]", sp.label, chain.join(",")));
    let script = work.join("filter.txt");
    tokio::fs::write(&script, graph.join(";")).await?;
    let os = |s: &str| OsString::from(s);
    let mut dec_args: Vec<OsString> = ["-hide_banner", "-v", "error", "-nostdin"].map(os).to_vec();
    dec_args.extend(input_args(&sp.inputs));
    dec_args.push(os("-/filter_complex"));
    dec_args.push(script.into_os_string());
    dec_args.extend(
        [
            "-map",
            "[fx]",
            "-an",
            "-frames:v",
            &frames.to_string(),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "pipe:1",
        ]
        .map(os),
    );
    let mut enc_args: Vec<OsString> = [
        "-hide_banner",
        "-v",
        "error",
        "-y",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-video_size",
        &format!("{w}x{h}"),
        "-framerate",
        &js_num(fps),
        "-i",
        "pipe:0",
        "-map",
        "0:v",
    ]
    .map(os)
    .to_vec();
    if plan.encoder == "h264_nvenc" {
        enc_args.extend(NVENC_ARGS.map(os));
        enc_args.extend(["-pix_fmt", "yuv420p"].map(os));
    } else {
        enc_args.extend(["-c:v", "utvideo", "-pix_fmt", "gbrap"].map(os));
    }
    enc_args.extend(["-frames:v", &frames.to_string()].map(os));
    enc_args.push(out.into_os_string());

    let mut dec = spawn(&ffmpeg, &dec_args, Stdio::null(), Stdio::piped())?;
    let dec_err = stderr_of(&mut dec);
    let mut enc = spawn(&ffmpeg, &enc_args, Stdio::piped(), Stdio::null())?;
    let enc_err = stderr_of(&mut enc);
    // Without pages, a few frames at once are steadied.
    let k = if workers.is_empty() { 4 } else { workers.len() };

    // Frames from the decoder, a few ahead of the pages.
    let (tx, mut decoded) = mpsc::channel::<Vec<u8>>(k);
    let mut stdout = dec.stdout.take().expect("the decoder's stdout is piped");
    let reader = Task(tokio::spawn(async move {
        for _ in 0..frames {
            let mut f = vec![0u8; frame_bytes];
            if stdout.read_exact(&mut f).await.is_err() || tx.send(f).await.is_err() {
                return;
            }
        }
    }));
    // Results to the encoder, in frame order.
    let (results, mut to_encode) = mpsc::channel::<Vec<u8>>(k);
    let mut stdin = enc.stdin.take().expect("the encoder's stdin is piped");
    let writer = Task(tokio::spawn(async move {
        while let Some(f) = to_encode.recv().await {
            stdin.write_all(&f).await?;
        }
        stdin.shutdown().await
    }));

    let cancel = req.cancel.clone();
    let drawing = async {
        let mut done = 0usize;
        let mut decoder_ended = false;
        let mut outs: Vec<Vec<u8>> = (0..k).map(|_| Vec::with_capacity(frame_bytes)).collect();
        while done < frames {
            let batch = k.min(frames - done);
            let mut inputs = Vec::with_capacity(batch);
            for _ in 0..batch {
                match if decoder_ended {
                    None
                } else {
                    decoded.recv().await
                } {
                    Some(f) => inputs.push(f),
                    None => {
                        // The source ends before the span does: transparent frames from here (as a plain render
                        // shows nothing of the clip there).
                        decoder_ended = true;
                        inputs.push(vec![0u8; frame_bytes]);
                    }
                }
            }
            if let Some(s) = &steadying {
                let moved = inputs.into_iter().enumerate().map(|(j, f)| {
                    let (s, at) = (s.clone(), done + j);
                    tokio::task::spawn_blocking(move || s.frame(at, f))
                });
                inputs = futures::future::try_join_all(moved)
                    .await
                    .map_err(|e| Stop::Failed(RenderError::Io(std::io::Error::other(e))))?;
            }
            if workers.is_empty() {
                for f in inputs {
                    if results.send(f).await.is_err() {
                        return Err(Stop::Encoder);
                    }
                }
                done += batch;
                report((before + (1.0 - before) * done as f64 / frames as f64).min(0.99));
                continue;
            }
            let metas: Vec<FrameMeta> = (0..batch)
                .map(|j| {
                    frame_meta(
                        l,
                        req.clip_start,
                        req.span.0 + (done + j) as i64,
                        fps,
                        Some(picture),
                    )
                })
                .collect();
            let draws = workers
                .iter_mut()
                .zip(&inputs)
                .zip(outs.iter_mut())
                .zip(&metas)
                .map(|(((wk, input), o), m)| wk.draw(m, input, o));
            for r in futures::future::join_all(draws).await {
                r.map_err(Stop::Failed)?;
            }
            req.rig.drawn.fetch_add(batch as u64, Ordering::Relaxed);
            for o in outs.iter_mut().take(batch) {
                let f = std::mem::replace(o, Vec::with_capacity(frame_bytes));
                if results.send(f).await.is_err() {
                    return Err(Stop::Encoder);
                }
            }
            done += batch;
            report((before + (1.0 - before) * done as f64 / frames as f64).min(0.99));
        }
        Ok::<(), Stop>(())
    };
    let drawn = tokio::select! {
        r = drawing => r,
        () = cancel.cancelled() => Err(Stop::Failed(RenderError::Cancelled)),
    };
    drop(reader);
    match drawn {
        Ok(()) => {}
        Err(Stop::Failed(e)) => return Err(e),
        // The encoder's own error is the reason (the pages only lost their reader).
        Err(Stop::Encoder) => {
            drop(results);
            drop(writer);
            return Err(finished(enc, enc_err, "encoding the effect span")
                .await
                .err()
                .unwrap_or(RenderError::Ffmpeg("the encoder stopped".into())));
        }
    }
    drop(results);
    let ended = async {
        let wrote = (&mut { writer }.0).await;
        // Every frame was read: the decoder has stopped, or stops now with nothing more to give. One that failed
        // gave the pages too few frames (they were padded): its error is the span's.
        let decoded = finished(dec, dec_err, "decoding the clip").await;
        let encoded = finished(enc, enc_err, "encoding the effect span").await;
        decoded?;
        encoded?;
        match wrote {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(RenderError::Io(e)),
            Err(e) => Err(RenderError::Io(std::io::Error::other(e))),
        }
    };
    tokio::select! {
        r = ended => r,
        () = req.cancel.cancelled() => Err(RenderError::Cancelled),
    }
}

/// Why drawing a span stopped early.
enum Stop {
    Failed(RenderError),
    /// The encoder took no more frames.
    Encoder,
}

/// The values a page gets on clip frame `c` (timeline frame `clip_start + c`), the picture at `picture` in the frame.
fn frame_meta(
    l: &Layer,
    clip_start: i64,
    c: i64,
    fps: f64,
    picture: Option<[u32; 4]>,
) -> FrameMeta {
    let t = (clip_start + c) as f64;
    FrameMeta {
        frame: c,
        time: c as f64 / fps,
        source_frame: layer_key_time(l, t),
        props: page_props_at_layer(l, t),
        picture,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn margins_follow_ffmpegs_rounding() {
        // Same shape: no margins, also when the sizes only round to it.
        assert!(!leaves_margins((1920, 1080), 1920, 1080));
        assert!(!leaves_margins((320, 180), 1920, 1080));
        assert!(!leaves_margins((1280, 720), 320, 180));
        // A portrait picture in a landscape frame, and the reverse.
        assert!(leaves_margins((1080, 1920), 1920, 1080));
        assert!(leaves_margins((1920, 1080), 1080, 1920));
        // 4:3 in 16:9.
        assert!(leaves_margins((640, 480), 1920, 1080));
        // 1919×1080 in 1920×1080 rounds to 1919 wide: one column uncovered.
        assert!(leaves_margins((1919, 1080), 1920, 1080));
    }
}
