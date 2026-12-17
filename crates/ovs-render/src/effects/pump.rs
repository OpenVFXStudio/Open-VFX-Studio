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
use tokio::sync::{Mutex, OnceCell, mpsc};

use super::cache::{
    EffectFile, EffectKey, SpanInfo, covering, effect_key, effects_dir, ext_of, page_hash,
    span_stem,
};
use super::worker::{page_file, read_scripts};
use super::{EffectChain, EffectWorker, FrameMeta, Transport};
use crate::compose::graph::{GraphOptions, Only, SourcePart, SpeedFiles, source_part};
use crate::compose::resolve::{Layer, LayerKind, LayerSource, Range};
use crate::compose::values::{layer_key_time, page_props_at_layer};
use crate::js::js_num;
use crate::scene::{
    CancellationToken, HOLD_TIMEOUT_MS, RenderError, SceneBrowser, file_stamp, sha,
};
use crate::speed_media::{bad, made_or_cached, stamp};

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
/// pump's listener in its proxy's allow list, and the workers of each chain, kept between spans until the rig is
/// closed (dropping it kills the browser).
pub struct EffectRig {
    gpu: bool,
    hold: Duration,
    running: OnceCell<Running>,
    idle: Mutex<HashMap<String, Vec<EffectWorker>>>,
    opened: AtomicUsize,
    drawn: AtomicU64,
}

struct Running {
    transport: Transport,
    browser: SceneBrowser,
}

impl Default for EffectRig {
    fn default() -> Self {
        Self::new()
    }
}

impl EffectRig {
    /// WebGL on the GPU unless `OVS_SCENE_GPU=0`; the render's hold timeout.
    pub fn new() -> Self {
        Self::with(
            crate::scene::scene_gpu(),
            Duration::from_millis(HOLD_TIMEOUT_MS),
        )
    }

    /// `gpu: false` draws WebGL with SwiftShader (the same on every PC); `hold` is the pages' hold timeout.
    pub fn with(gpu: bool, hold: Duration) -> Self {
        EffectRig {
            gpu,
            hold,
            running: OnceCell::new(),
            idle: Mutex::new(HashMap::new()),
            opened: AtomicUsize::new(0),
            drawn: AtomicU64::new(0),
        }
    }

    /// Effect host pages opened so far.
    pub fn workers_opened(&self) -> usize {
        self.opened.load(Ordering::Relaxed)
    }

    /// Frames drawn through effect pages so far.
    pub fn frames_drawn(&self) -> u64 {
        self.drawn.load(Ordering::Relaxed)
    }

    /// Whether the browser has been launched.
    pub fn launched(&self) -> bool {
        self.running.initialized()
    }

    /// Closes the idle workers and the browser.
    pub async fn close(self) {
        for w in self.idle.into_inner().into_values().flatten() {
            w.close().await;
        }
        if let Some(r) = self.running.into_inner() {
            r.browser.close().await;
        }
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

    /// `n` workers for `chain` (`key` names it with its pages' contents and the frame): idle ones first, the rest
    /// opened at once.
    #[allow(clippy::too_many_arguments)]
    async fn take(
        &self,
        key: &str,
        chain: &EffectChain,
        n: usize,
        project_dir: &Path,
        (w, h): (u32, u32),
        fps: f64,
        cancel: &CancellationToken,
    ) -> Result<Vec<EffectWorker>, RenderError> {
        let mut workers: Vec<EffectWorker> = {
            let mut idle = self.idle.lock().await;
            let list = idle.entry(key.to_string()).or_default();
            let k = list.len().saturating_sub(n);
            list.split_off(k)
        };
        if workers.len() < n {
            let r = self.running(cancel).await?;
            let opening = (workers.len()..n).map(|_| {
                EffectWorker::open(
                    &r.browser,
                    &r.transport,
                    project_dir,
                    chain,
                    w,
                    h,
                    fps,
                    self.hold,
                    Some(cancel),
                )
            });
            let opened = futures::future::join_all(opening).await;
            self.opened.fetch_add(opened.len(), Ordering::Relaxed);
            let mut failed = None;
            for o in opened {
                match o {
                    Ok(wk) => workers.push(wk),
                    Err(e) => failed = failed.or(Some(e)),
                }
            }
            if let Some(e) = failed {
                // The good ones go back for the next span; this one fails.
                self.give_back(key, workers).await;
                return Err(e);
            }
        }
        Ok(workers)
    }

    async fn give_back(&self, key: &str, workers: Vec<EffectWorker>) {
        self.idle
            .lock()
            .await
            .entry(key.to_string())
            .or_default()
            .extend(workers);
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
    /// The frame the pages draw (the project size).
    pub w: u32,
    pub h: u32,
    pub use_proxies: bool,
    /// As [`GraphOptions::speed_files`]: a reversed clip's intermediates, by item id.
    pub speed_files: HashMap<String, SpeedFiles>,
    /// As [`GraphOptions::alpha_files`].
    pub alpha_files: HashSet<String>,
    /// Workers to draw with at once ([`super::effect_pages_for`]); at least one.
    pub pages: usize,
    pub cancel: CancellationToken,
    pub progress: Option<SpanProgress>,
}

/// What a span needs worked out before it is looked up or made.
struct SpanPlan {
    key: String,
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

/// The input files of argument groups (the value after each `-i`).
fn input_files(inputs: &[Vec<String>]) -> Vec<String> {
    inputs
        .iter()
        .filter_map(|g| g.iter().position(|a| a == "-i").and_then(|i| g.get(i + 1)))
        .cloned()
        .collect()
}

fn part_text(sp: &SourcePart) -> String {
    let inputs: Vec<String> = sp.inputs.iter().map(|g| g.join("\u{1f}")).collect();
    format!(
        "{}\n{}\n[{}]{}",
        inputs.join("\u{1e}"),
        sp.filters.join(";"),
        sp.label,
        sp.chain.join(",")
    )
}

/// The picture of the first video stream of `file` as it plays (a quarter or three quarters turned: its sides
/// swapped), and whether it carries transparency.
async fn probe_picture(file: &str) -> Result<(u32, u32, bool), RenderError> {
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

/// Whether a `pw`×`ph` picture fitted inside `w`×`h` (as `scale=…:force_original_aspect_ratio=decrease` rounds it)
/// leaves part of the frame uncovered.
pub(crate) fn leaves_margins((pw, ph): (u32, u32), w: u32, h: u32) -> bool {
    let (pw, ph, w, h) = (
        u64::from(pw.max(1)),
        u64::from(ph.max(1)),
        u64::from(w),
        u64::from(h),
    );
    let fit_w = ((h * pw + ph / 2) / ph).min(w);
    let fit_h = ((w * ph + pw / 2) / pw).min(h);
    fit_w < w || fit_h < h
}

/// The page file's header for `path`, or an error naming it.
async fn header_of(project_dir: &Path, path: &str) -> Result<EffectHeader, RenderError> {
    let fail = |message: String| RenderError::Effect {
        path: path.to_string(),
        frame: None,
        message,
    };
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

async fn plan(req: &EffectSpanReq) -> Result<SpanPlan, RenderError> {
    let l = &req.layer;
    file_source(l)?;
    if l.pages.is_empty() {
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
    let options = |range: Range| GraphOptions {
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
    };
    // The whole layer's source part: what every span of it is decoded by (the key holds no span).
    let whole = source_part(
        l,
        &options(Range {
            start: l.start,
            end: l.end,
        }),
        0,
        0,
        l.end - l.start,
    )
    .map_err(|e| bad(e.to_string()))?;
    let files = input_files(&whole.inputs);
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
    let clip = json!({
        "source": l.source,
        "speed": l.speed,
        "mask": l.mask,
        "from": l.start - req.clip_start,
        "to": l.end - req.clip_start,
        "useProxies": req.use_proxies,
    })
    .to_string();
    let mut pages = vec![];
    let mut chain = vec![];
    for p in &l.pages {
        let (dir, rel) = (req.project_dir.clone(), p.effect.clone());
        let hash = tokio::task::spawn_blocking(move || page_hash(&dir, &rel))
            .await
            .map_err(|e| RenderError::Io(std::io::Error::other(e)))?
            .map_err(|e| RenderError::Effect {
                path: p.effect.clone(),
                frame: None,
                message: format!("the effect page cannot be read: {e}"),
            })?;
        let header = header_of(&req.project_dir, &p.effect).await?;
        let settings = serde_json::to_string(&p.settings).unwrap_or_default();
        pages.push((p.effect.clone(), hash, settings));
        chain.push((p.effect.clone(), header));
    }
    let (host, runtime, _) = read_scripts().await?;
    let runtime = sha(&[host.as_bytes(), runtime.as_bytes()]);
    let (pw, ph, alpha) = probe_picture(&files[0]).await?;
    let transparent = l.mask.is_some()
        || alpha
        || leaves_margins((pw, ph), req.w, req.h)
        || chain.iter().any(|(_, h)| h.alpha);
    let nvenc = !transparent
        && ovs_media::detect_encoders()
            .await?
            .available
            .iter()
            .any(|e| e == "h264_nvenc");
    let encoder = if nvenc { "h264_nvenc" } else { "utvideo" };
    let size = (req.w, req.h);
    let key = effect_key(&EffectKey {
        stamps,
        source_part: part_text(&whole),
        clip,
        pages: pages.clone(),
        runtime: runtime.clone(),
        fps: req.fps,
        size,
        encoder: encoder.into(),
    });
    let chain_key = sha(&[
        serde_json::to_string(&pages).unwrap_or_default().as_bytes(),
        runtime.as_bytes(),
        format!("{}x{}@{}", req.w, req.h, js_num(req.fps)).as_bytes(),
    ]);
    Ok(SpanPlan {
        key,
        encoder,
        picture: (f64::from(pw), f64::from(ph)),
        chain: EffectChain { pages: chain },
        chain_key,
        options: options(Range {
            start: req.clip_start + a,
            end: req.clip_start + b,
        }),
    })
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
    {
        let (d, k, span, cs) = (dir.clone(), plan.key.clone(), req.span, req.clip_start);
        if let Some(hit) = tokio::task::spawn_blocking(move || covering(&d, &k, span, cs))
            .await
            .ok()
            .flatten()
        {
            report(1.0);
            return Ok(hit);
        }
    }
    tokio::fs::create_dir_all(&dir).await?;
    let stem = span_stem(&plan.key, req.span);
    let dest = dir.join(format!("{stem}.{}", ext_of(plan.encoder)));
    let frames = (req.span.1 - req.span.0) as usize;
    let n = req.pages.clamp(1, frames.max(1));
    let mut workers = req
        .rig
        .take(
            &plan.chain_key,
            &plan.chain,
            n,
            &req.project_dir,
            (req.w, req.h),
            req.fps,
            &req.cancel,
        )
        .await?;
    let work = TempDir::new_in(&dir, "pump").await?;
    let made = with_temp_output(&dest, |tmp| {
        pump(&req, &plan, &mut workers, work.path(), tmp, &report)
    })
    .await;
    drop(work);
    let file = made_or_cached(&dest, made).await?;
    // The pages' own loads, as project paths with their stamps, so a changed file they read is a new span.
    let project = std::fs::canonicalize(&req.project_dir)
        .map(ovs_media::platform::strip_verbatim)
        .unwrap_or_else(|_| req.project_dir.clone());
    let mut loads: Vec<(String, Option<String>)> = workers
        .iter()
        .flat_map(EffectWorker::loads)
        .map(|p| {
            let rel = p.strip_prefix(&project).map_or_else(
                |_| p.to_string_lossy().into_owned(),
                |r| r.to_string_lossy().replace('\\', "/"),
            );
            (rel, file_stamp(&p))
        })
        .collect();
    loads.sort();
    loads.dedup();
    req.rig.give_back(&plan.chain_key, workers).await;
    let info = SpanInfo {
        first: req.span.0,
        end: req.span.1,
        picture: plan.picture,
        encoder: plan.encoder.into(),
        loads,
    };
    let text = serde_json::to_vec_pretty(&info).map_err(std::io::Error::other)?;
    let json_file = dir.join(format!("{stem}.json"));
    with_temp_output(&json_file, |tmp| async move {
        tokio::fs::write(tmp, text).await?;
        Ok::<(), RenderError>(())
    })
    .await?;
    report(1.0);
    Ok(EffectFile {
        file: file.to_string_lossy().into_owned(),
        first: req.span.0,
        picture: plan.picture,
        clip_start: req.clip_start,
    })
}

fn spawn(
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
    cmd.spawn()
        .map_err(|e| RenderError::Ffmpeg(format!("cannot start ffmpeg: {e}")))
}

/// A task aborted when dropped.
struct Task<T>(tokio::task::JoinHandle<T>);
impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Reads all of a child's stderr (its error, if it fails).
fn stderr_of(child: &mut Child) -> Task<String> {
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

async fn finished(mut child: Child, err: Task<String>, what: &str) -> Result<(), RenderError> {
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
    dec_args.extend(sp.inputs.iter().flatten().map(|a| os(a)));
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
    let k = workers.len();

    // Frames from the decoder, a few ahead of the pages.
    let (tx, mut decoded) = mpsc::channel::<Vec<u8>>(2 * k);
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
    let (results, mut to_encode) = mpsc::channel::<Vec<u8>>(2 * k);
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
            let metas: Vec<FrameMeta> = (0..batch)
                .map(|j| frame_meta(l, req.clip_start, req.span.0 + (done + j) as i64, fps))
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
            report((done as f64 / frames as f64).min(0.99));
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

/// The values a page gets on clip frame `c` (timeline frame `clip_start + c`).
fn frame_meta(l: &Layer, clip_start: i64, c: i64, fps: f64) -> FrameMeta {
    let t = (clip_start + c) as f64;
    FrameMeta {
        frame: c,
        time: c as f64 / fps,
        source_frame: layer_key_time(l, t),
        props: page_props_at_layer(l, t),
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
