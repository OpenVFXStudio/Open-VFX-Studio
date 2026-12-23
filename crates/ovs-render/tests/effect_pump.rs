//! Stage 3 Task 9: the pump decodes a clip through the graph's own source part, draws it through its page effects and
//! keeps the result per clip span (ovs-dev `docs/superpowers/plans/2026-12-18-effect-pages.md`). Real renders: the
//! dev cache's chrome-headless-shell (WebGL on SwiftShader unless `OVS_SCENE_GPU=1`) and OVS's ffmpeg. Needs the built
//! scene package (`pnpm --filter @ovs/scene build`).
use ovs_project::{
    Asset, AssetKind, ClipEffect, ClipItem, CreateProjectOpts, DEFAULT_TRANSFORM, Item, Keyed,
    State, create_project,
};
use ovs_render::compose::graph::{Reversed, SpeedFiles};
use ovs_render::compose::resolve::alpha_files;
use ovs_render::effects::{
    EffectFile, EffectRig, EffectSpanReq, FrameRig, effect_pages_for, effect_span, effects_dir,
    frame_effect_files, prune_effect_cache, prune_effect_files,
};
use ovs_render::scene::{CancellationToken, HOLD_TIMEOUT_MS};
use ovs_render::{
    Range, RenderError, TimelineRenderReq, preset, render_timeline, resolve_timeline,
};
use serde_json::{Map, json};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::sync::{Semaphore, mpsc};

use crate::render_timeline::small;

/// Each test launches its own Chrome and renders; cap how many run at once.
static RIGS: Semaphore = Semaphore::const_new(2);

const W: u32 = 320;
const H: u32 = 180;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

/// The prerequisites, checked loudly (never a silent skip).
fn prerequisites() {
    ovs_media::ffmpeg_path().expect("ffmpeg not found: set OVS_FFMPEG");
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

fn new_rig() -> Arc<EffectRig> {
    rig_of(6)
}

fn rig_of(budget: usize) -> Arc<EffectRig> {
    Arc::new(EffectRig::with(
        gpu(),
        Duration::from_millis(HOLD_TIMEOUT_MS),
        budget,
    ))
}

async fn close(rig: Arc<EffectRig>) {
    if let Ok(r) = Arc::try_unwrap(rig) {
        r.close().await;
    }
}

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "ovs-effect-pump-{}-{:08x}",
            std::process::id(),
            fastrand::u32(..)
        ));
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn ffmpeg_make(args: &[&str], out: &Path) {
    let mut a: Vec<OsString> = ["-y", "-hide_banner", "-loglevel", "error"]
        .iter()
        .map(OsString::from)
        .collect();
    a.extend(args.iter().map(OsString::from));
    a.push(out.as_os_str().to_owned());
    ovs_media::run(&ovs_media::ffmpeg_path().unwrap(), &a, Default::default())
        .await
        .unwrap();
}

/// A 320×180 video of 64 frames at 30 fps, with a tone, whose frame N is N in binary: six bands from the top, band b
/// light when bit b of N is set and dark grey (never black) when not (as the stage 2 speed tests).
async fn coded_source(dir: &Path, name: &str) -> String {
    // Made once, for all the tests.
    static MADE: tokio::sync::OnceCell<Vec<u8>> = tokio::sync::OnceCell::const_new();
    let made = MADE.get_or_init(async || {
        let tmp = TempDir::new();
        let file = coded_source_at(&tmp.0, "coded.mkv", 30).await;
        std::fs::read(file).unwrap()
    });
    let out = dir.join(name);
    std::fs::write(&out, made.await).unwrap();
    out.to_string_lossy().into_owned()
}

/// [`coded_source`] at `fps` frames a second.
async fn coded_source_at(dir: &Path, name: &str, fps: u32) -> String {
    let out = dir.join(name);
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            &format!("color=black:s=320x180:r={fps},format=gray,geq=lum='if(bitand(N,pow(2,floor(Y/30))),235,40)'"),
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000",
            "-frames:v",
            "64",
            "-shortest",
            "-c:v",
            "ffv1",
            "-c:a",
            "pcm_s16le",
        ],
        &out,
    )
    .await;
    out.to_string_lossy().into_owned()
}

/// A mask of `frames` frames: frame N white on its left half when `N + first` is even, on its right half when odd.
async fn parity_mask(dir: &Path, name: &str, frames: i64, first: i64) -> String {
    let out = dir.join(name);
    let lum = format!("lum='if(eq(mod(N+{first},2),0),if(lt(X,160),255,0),if(lt(X,160),0,255))'");
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            &format!("color=black:s=320x180:r=30,format=gray,geq={lum}"),
            "-frames:v",
            &frames.to_string(),
            "-c:v",
            "ffv1",
        ],
        &out,
    )
    .await;
    out.to_string_lossy().into_owned()
}

fn asset(id: &str, path: &str, kind: AssetKind, frames: i64, (w, h): (f64, f64)) -> Asset {
    let video = kind == AssetKind::Video;
    Asset {
        id: id.into(),
        path: path.into(),
        kind,
        duration_frames: frames,
        src_fps: video.then_some(30.0),
        width: Some(w),
        height: Some(h),
        has_audio: video,
        vfr: false,
        proxy: None,
        missing: None,
        meta: Map::new(),
        role: None,
        of: None,
        mask_from_sec: None,
        mask_to_sec: None,
        alpha: None,
        marks: None,
    }
}

fn clip(id: &str, start: i64, asset: &str, (a, b): (i64, i64)) -> ClipItem {
    ClipItem {
        id: id.into(),
        start,
        version: 1,
        asset: asset.into(),
        r#in: a,
        out: b,
        volume_db: Keyed::Num(0.0),
        transform: DEFAULT_TRANSFORM,
        color: None,
        effects: None,
        mask: None,
        chroma: None,
        steady: None,
        shapes: None,
        audio: None,
        linked_to: None,
        link: None,
        speed: None,
        speed_from: None,
        sound: None,
        beats: None,
        speed_cut: None,
        smooth: None,
        duration: None,
        transition: None,
        fade_in: None,
        fade_out: None,
        sound_fade_in: None,
        sound_fade_out: None,
    }
}

fn with_speed(c: ClipItem, speed: Keyed) -> ClipItem {
    c.try_with_speed(speed, None).unwrap()
}

fn ramp(a: f64, b: f64, last: i64) -> Keyed {
    Keyed::Keys {
        keys: vec![
            ovs_project::Key {
                f: 0,
                v: a,
                ease: None,
                ..Default::default()
            },
            ovs_project::Key {
                f: last,
                v: b,
                ease: None,
                ..Default::default()
            },
        ],
    }
}

fn masked(mut c: ClipItem, mask: &str) -> ClipItem {
    c.mask = Some(ovs_project::Mask {
        asset: mask.into(),
        invert: false,
        feather: 0.0,
        grow: 0.0,
    });
    c
}

/// `c` with the page effect `effect` and these settings.
fn with_page(mut c: ClipItem, effect: &str, settings: serde_json::Value) -> ClipItem {
    let e: ClipEffect = serde_json::from_value(json!({
        "id": format!("fx-{}", c.id),
        "effect": effect,
        "on": true,
        "settings": settings,
    }))
    .unwrap();
    c.effects = Some(vec![e]);
    c
}

fn header(title: &str, settings: serde_json::Value, alpha: bool) -> String {
    let h =
        json!({"title": title, "about": "A test effect.", "settings": settings, "alpha": alpha});
    format!("<!-- ovs-effect: {h} -->")
}

fn shader_page(title: &str, settings: serde_json::Value, glsl: &str) -> String {
    format!(
        "{}\n<!doctype html><html><head></head><body><script>\novs.shader({{glsl: `{glsl}`}})\n</script></body></html>\n",
        header(title, settings, false)
    )
}

const IDENTITY: &str = "void main() { ovs_color = texture(ovs_input, ovs_uv); }";
/// The effect every test but the settings one uses: a project path with a space and Korean.
const EFFECT: &str = "effects/그대로 identity.html";

/// A 320×180, 30 fps project folder with a space and Korean in its name, holding the identity effect.
struct Proj {
    _tmp: TempDir,
    dir: PathBuf,
    project: ovs_project::Project,
    sequence: ovs_project::Sequence,
}

impl Proj {
    fn new() -> Proj {
        Proj::sized(W, H)
    }

    /// [`Proj::new`] of another size.
    fn sized(w: u32, h: u32) -> Proj {
        let tmp = TempDir::new();
        let dir = tmp.0.join("효과 테스트 project");
        std::fs::create_dir_all(dir.join("effects")).unwrap();
        std::fs::write(dir.join(EFFECT), shader_page("Same", json!([]), IDENTITY)).unwrap();
        let (project, sequence) = create_project(
            "t",
            CreateProjectOpts {
                fps: Some(30.0),
                width: Some(w as i64),
                height: Some(h as i64),
            },
        );
        Proj {
            _tmp: tmp,
            dir,
            project,
            sequence,
        }
    }

    fn add_asset(&mut self, a: Asset) {
        self.project.assets.insert(a.id.clone(), a);
    }

    /// A state with `clips` on the first video track, one after another as placed.
    fn state(&self, clips: &[ClipItem]) -> State {
        let mut seq = self.sequence.clone();
        seq.tracks[0].items = clips.iter().cloned().map(Item::Clip).collect();
        State::new(self.project.clone(), vec![seq])
    }

    fn seq(&self) -> &str {
        &self.sequence.id
    }
}

/// The span `span` (whole clip when `None`) of clip `id` of `state` through its effects, drawn at the project size.
#[allow(clippy::too_many_arguments)]
async fn pump(
    rig: &Arc<EffectRig>,
    p: &Proj,
    state: &State,
    id: &str,
    span: Option<(i64, i64)>,
    pages: usize,
    cancel: CancellationToken,
    progress: Option<ovs_render::effects::SpanProgress>,
) -> Result<EffectFile, RenderError> {
    pump_at(
        rig,
        p,
        state,
        id,
        span,
        pages,
        cancel,
        progress,
        (W, H, 1.0),
    )
    .await
}

/// [`pump`] drawn at `w`×`h`, `scale` drawn pixels per project pixel.
#[allow(clippy::too_many_arguments)]
async fn pump_at(
    rig: &Arc<EffectRig>,
    p: &Proj,
    state: &State,
    id: &str,
    span: Option<(i64, i64)>,
    pages: usize,
    cancel: CancellationToken,
    progress: Option<ovs_render::effects::SpanProgress>,
    (w, h, scale): (u32, u32, f64),
) -> Result<EffectFile, RenderError> {
    let total = state.sequences[p.seq()].tracks[0]
        .items
        .iter()
        .map(|i| i.end())
        .max()
        .unwrap();
    let dir_s = p.dir.to_string_lossy().into_owned();
    let layers = resolve_timeline(
        state,
        p.seq(),
        Range {
            start: 0,
            end: total,
        },
        &dir_s,
    )
    .unwrap();
    let layer = layers
        .into_iter()
        .find(|l| l.item_id == id && l.kind == ovs_render::LayerKind::Video)
        .unwrap();
    let c = state.sequences[p.seq()].tracks[0]
        .items
        .iter()
        .find_map(|i| match i {
            Item::Clip(c) if c.id == id => Some(c.clone()),
            _ => None,
        })
        .unwrap();
    let mut speed_files = HashMap::new();
    if layer.time_map().is_some_and(|tm| tm.reverse()) {
        let a = &state.project.assets[&c.asset];
        let file = ovs_render::speed_media::reversed_file(
            Path::new(&a.path),
            (c.r#in, c.out),
            30.0,
            false,
            &p.dir,
        )
        .await
        .unwrap();
        speed_files.insert(
            c.id.clone(),
            SpeedFiles {
                clip: Some(Reversed {
                    file: file.to_string_lossy().into_owned(),
                    end: c.out,
                }),
                mask: mask_reversed(p, state, &c).await,
                smooth: None,
            },
        );
    }
    effect_span(EffectSpanReq {
        rig: rig.clone(),
        project_dir: p.dir.clone(),
        layer,
        clip_start: c.start,
        span: span.unwrap_or((0, c.len())),
        fps: 30.0,
        w,
        h,
        scale,
        use_proxies: false,
        speed_files,
        alpha_files: alpha_files(&state.project, &dir_s),
        readings: Default::default(),
        pages,
        cancel,
        progress,
    })
    .await
}

async fn pump_all(rig: &Arc<EffectRig>, p: &Proj, state: &State, id: &str) -> EffectFile {
    pump(rig, p, state, id, None, 2, CancellationToken::new(), None)
        .await
        .unwrap()
}

/// The reversed intermediate of the part of a reversed clip's range its mask covers, as the render makes it.
async fn mask_reversed(p: &Proj, state: &State, c: &ClipItem) -> Option<Reversed> {
    let m = state.project.assets.get(&c.mask.as_ref()?.asset)?;
    let from = (m.mask_from_sec.unwrap_or(0.0) * 30.0).round() as i64;
    let to = m
        .mask_to_sec
        .filter(|t| *t > m.mask_from_sec.unwrap_or(0.0))
        .map(|t| (t * 30.0).round() as i64);
    let (lo, hi) = (c.r#in.max(from), to.map_or(c.out, |t| c.out.min(t)));
    (lo < hi).then_some(())?;
    let file = ovs_render::speed_media::reversed_file(
        Path::new(&m.path),
        (lo - from, hi - from),
        30.0,
        false,
        &p.dir,
    )
    .await
    .unwrap();
    Some(Reversed {
        file: file.to_string_lossy().into_owned(),
        end: hi,
    })
}

/// Every frame of `file` as RGBA at `w`×`h`.
fn rgba_frames(file: &Path, (w, h): (u32, u32)) -> Vec<Vec<u8>> {
    let r = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(file)
        .args([
            "-vf",
            &format!("scale={w}:{h}"),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-",
        ])
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    r.stdout
        .chunks((w * h * 4) as usize)
        .map(<[u8]>::to_vec)
        .collect()
}

/// An RGBA frame over black, in grey.
fn over_black(f: &[u8]) -> Vec<u8> {
    f.chunks(4)
        .map(|p| {
            let y = 0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64;
            (y * p[3] as f64 / 255.0).round() as u8
        })
        .collect()
}

/// The mean grey level of `x0..x1` × `y0..y1` of a 320×180 grey frame.
fn mean(f: &[u8], (x0, x1): (usize, usize), (y0, y1): (usize, usize)) -> f64 {
    let mut s = 0.0;
    for y in y0..y1 {
        for x in x0..x1 {
            s += f[y * 320 + x] as f64;
        }
    }
    s / ((x1 - x0) * (y1 - y0)) as f64
}

/// The coded source frame shown in `x` × the whole height, or `None` where nothing of it shows (black).
fn coded(f: &[u8], x: (usize, usize)) -> Option<i64> {
    let band = 30;
    let means: Vec<f64> = (0..6)
        .map(|b| mean(f, x, (b * band + band / 4, b * band + band - band / 4)))
        .collect();
    if means.iter().all(|&m| m < 15.0) {
        return None;
    }
    Some(
        means
            .iter()
            .enumerate()
            .filter(|(_, m)| **m > 137.0)
            .map(|(b, _)| 1 << b)
            .sum(),
    )
}

/// The left and right halves' codes of each grey frame.
fn halves(frames: &[Vec<u8>]) -> Vec<(Option<i64>, Option<i64>)> {
    frames
        .iter()
        .map(|f| (coded(f, (40, 120)), coded(f, (200, 280))))
        .collect()
}

/// A plain render of `state` (render_timeline, at 320×180), every frame back at 320×180 in grey.
async fn plain_render(p: &Proj, state: &State) -> Vec<Vec<u8>> {
    plain_render_in(p, state, 60.0).await
}

/// [`plain_render`] in chunks of `chunk_sec`.
async fn plain_render_in(p: &Proj, state: &State, chunk_sec: f64) -> Vec<Vec<u8>> {
    let out = p.dir.join(format!("보통 plain {chunk_sec}.mp4"));
    let (tx, rx) = mpsc::channel(4096);
    drop(rx);
    render_timeline(TimelineRenderReq {
        project_dir: p.dir.clone(),
        state: Arc::new(state.clone()),
        seq_id: p.seq().to_string(),
        preset: small(),
        out_file: out.clone(),
        chunk_sec: Some(chunk_sec),
        cancel: CancellationToken::new(),
        progress: tx,
        runtime_js: ovs_render::scene::scene_runtime_path(),
        range: None,
    })
    .await
    .unwrap();
    rgba_frames(&out, (W, H))
        .iter()
        .map(|f| over_black(f))
        .collect()
}

/// Files in the project's effect cache (names), work folders included.
fn cache_entries(p: &Proj) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(effects_dir(&p.dir))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn spans(p: &Proj) -> usize {
    cache_entries(p)
        .iter()
        .filter(|n| n.ends_with(".json"))
        .count()
}

/// Through an identity effect, every frame of a clip at 1×, 0.25×, on a 1 → 0.25 ramp, reversed (−1×), masked, and
/// masked at 0.5× and masked reversed (its mask read from its own reversed intermediate), is the frame a plain render
/// of that clip shows on that timeline frame (the mask's half included).
#[tokio::test(flavor = "multi_thread")]
async fn pump_frames_match_the_plain_render() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    // The mask covers source frames 16..64: its frame N is source frame N + 16.
    let mask_file = parity_mask(&p.dir, "마스크 mask.mkv", 48, 16).await;
    let mut k = asset("k", &mask_file, AssetKind::Video, 48, (320.0, 180.0));
    k.has_audio = false;
    k.role = Some("mask".into());
    k.of = Some("src".into());
    k.mask_from_sec = Some(16.0 / 30.0);
    k.mask_to_sec = Some(64.0 / 30.0);
    p.add_asset(k);

    let mut clips: Vec<ClipItem> = vec![];
    let mut place = |c: ClipItem| {
        let start = clips.iter().map(|c| c.start + c.len()).max().unwrap_or(0);
        let mut c = c;
        c.start = start;
        clips.push(c);
    };
    place(clip("one", 0, "src", (3, 40)));
    place(with_speed(
        clip("quarter", 0, "src", (20, 30)),
        Keyed::Num(0.25),
    ));
    place(with_speed(
        clip("ramp", 0, "src", (0, 40)),
        ramp(1.0, 0.25, 30),
    ));
    place(with_speed(
        clip("back", 0, "src", (4, 44)),
        Keyed::Num(-1.0),
    ));
    place(masked(clip("masked", 0, "src", (10, 40)), "k"));
    place(masked(
        with_speed(clip("masked slow", 0, "src", (12, 32)), Keyed::Num(0.5)),
        "k",
    ));
    place(masked(
        with_speed(clip("masked back", 0, "src", (20, 40)), Keyed::Num(-1.0)),
        "k",
    ));
    let plain = plain_render(&p, &p.state(&clips)).await;
    let plain = halves(&plain);
    let fx: Vec<ClipItem> = clips
        .iter()
        .map(|c| with_page(c.clone(), EFFECT, json!({})))
        .collect();
    let state = p.state(&fx);
    let rig = new_rig();
    let mut bad = vec![];
    for c in &fx {
        let f = pump_all(&rig, &p, &state, &c.id).await;
        assert_eq!((f.first, f.clip_start), (0, c.start));
        assert_eq!(f.picture, (320.0, 180.0));
        let got = halves(
            &rgba_frames(Path::new(&f.file), (W, H))
                .iter()
                .map(|f| over_black(f))
                .collect::<Vec<_>>(),
        );
        assert_eq!(got.len() as i64, c.len(), "{}", c.id);
        for (k, g) in got.iter().enumerate() {
            let want = plain[c.start as usize + k];
            if *g != want {
                bad.push((c.id.clone(), k, want, *g));
            }
        }
        // The codes are real (not two blank pictures agreeing).
        assert!(
            got.iter().any(|g| g.0.is_some() || g.1.is_some()),
            "{} shows nothing",
            c.id
        );
        let masked = c.mask.is_some();
        assert_eq!(
            f.file.ends_with(".mkv"),
            masked || !nvenc().await,
            "{}",
            f.file
        );
    }
    assert!(bad.is_empty(), "(clip, frame, plain, pump): {bad:?}");
    close(rig).await;
}

async fn nvenc() -> bool {
    ovs_media::detect_encoders()
        .await
        .unwrap()
        .available
        .iter()
        .any(|e| e == "h264_nvenc")
}

fn alpha_at(f: &[u8], x: u32, y: u32) -> u8 {
    f[((y * W + x) * 4 + 3) as usize]
}

/// Transparency survives the page and the cache (`utvideo`): a masked clip keeps alpha 0 where its mask is black, a
/// portrait picture in the landscape frame keeps its margins clear, and a VP9 source with alpha keeps its own.
#[tokio::test(flavor = "multi_thread")]
async fn transparency_survives_the_pump() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    // A mask whose left half is white, the whole time.
    let mask_file = p.dir.join("왼쪽 mask.mkv");
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=black:s=320x180:r=30,format=gray,geq=lum='if(lt(X,160),255,0)'",
            "-frames:v",
            "64",
            "-c:v",
            "ffv1",
        ],
        &mask_file,
    )
    .await;
    let mut k = asset(
        "k",
        &mask_file.to_string_lossy(),
        AssetKind::Video,
        64,
        (320.0, 180.0),
    );
    k.has_audio = false;
    k.role = Some("mask".into());
    k.of = Some("src".into());
    k.mask_from_sec = Some(0.0);
    p.add_asset(k);
    // A portrait picture (90×160) and a VP9 picture with alpha (left half clear).
    let tall = p.dir.join("세로 tall.mkv");
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=white:s=90x160:r=30",
            "-frames:v",
            "20",
            "-c:v",
            "ffv1",
        ],
        &tall,
    )
    .await;
    let mut t = asset(
        "tall",
        &tall.to_string_lossy(),
        AssetKind::Video,
        20,
        (90.0, 160.0),
    );
    t.has_audio = false;
    p.add_asset(t);
    let vp9 = p.dir.join("투명 alpha.webm");
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=white:s=320x180:r=30,format=yuva420p,geq=lum='lum(X,Y)':cb='cb(X,Y)':cr='cr(X,Y)':a='if(lt(X,160),0,255)'",
            "-frames:v",
            "20",
            "-c:v",
            "libvpx-vp9",
            "-pix_fmt",
            "yuva420p",
            "-auto-alt-ref",
            "0",
        ],
        &vp9,
    )
    .await;
    let mut v = asset(
        "vp9",
        &vp9.to_string_lossy(),
        AssetKind::Video,
        20,
        (320.0, 180.0),
    );
    v.has_audio = false;
    v.alpha = Some(true);
    p.add_asset(v);
    let clips = vec![
        with_page(
            masked(clip("masked", 0, "src", (0, 20)), "k"),
            EFFECT,
            json!({}),
        ),
        with_page(clip("tall", 20, "tall", (0, 20)), EFFECT, json!({})),
        with_page(clip("vp9", 40, "vp9", (0, 20)), EFFECT, json!({})),
    ];
    let state = p.state(&clips);
    let rig = new_rig();

    let m = pump_all(&rig, &p, &state, "masked").await;
    assert!(m.file.ends_with(".mkv"), "{}", m.file);
    for f in rgba_frames(Path::new(&m.file), (W, H)) {
        assert_eq!((alpha_at(&f, 80, 90), alpha_at(&f, 240, 90)), (255, 0));
    }

    let t = pump_all(&rig, &p, &state, "tall").await;
    assert!(t.file.ends_with(".mkv"), "{}", t.file);
    assert_eq!(t.picture, (90.0, 160.0));
    // 90×160 fitted into 320×180 is 101×180 in the middle: x 109..210.
    for f in rgba_frames(Path::new(&t.file), (W, H)) {
        assert_eq!(
            (
                alpha_at(&f, 20, 90),
                alpha_at(&f, 105, 90),
                alpha_at(&f, 160, 90),
                alpha_at(&f, 214, 90),
                alpha_at(&f, 300, 90)
            ),
            (0, 0, 255, 0, 0)
        );
    }

    let a = pump_all(&rig, &p, &state, "vp9").await;
    assert!(a.file.ends_with(".mkv"), "{}", a.file);
    for f in rgba_frames(Path::new(&a.file), (W, H)) {
        assert_eq!((alpha_at(&f, 60, 90), alpha_at(&f, 260, 90)), (0, 255));
    }
    close(rig).await;
}

/// A clip whose result cannot be transparent is kept with NVENC (`.mp4`, H.264) where there is one.
#[tokio::test(flavor = "multi_thread")]
async fn nvenc_when_nothing_is_transparent() {
    if !nvenc().await {
        eprintln!("no NVENC on this PC: nvenc_when_nothing_is_transparent skipped");
        return;
    }
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let state = p.state(&[with_page(clip("c", 0, "src", (0, 20)), EFFECT, json!({}))]);
    let rig = new_rig();
    let f = pump_all(&rig, &p, &state, "c").await;
    assert!(f.file.ends_with(".mp4"), "{}", f.file);
    let probe = ovs_media::probe(Path::new(&f.file)).await.unwrap();
    assert_eq!(probe.width, Some(W));
    let r = std::process::Command::new(ovs_media::ffprobe_path().unwrap())
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries"])
        .args(["stream=codec_name", "-of", "csv=p=0"])
        .arg(&f.file)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&r.stdout).trim(), "h264");
    close(rig).await;
}

/// Frames 10..20 of a ramp clip come from the span 0..60 already made (no page opened, no frame drawn); 50..70 is
/// not inside it and is made, and its first frames are the big span's frames 50..60 (a span decodes as the whole).
#[tokio::test(flavor = "multi_thread")]
async fn covering_span_is_reused() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let c = with_page(
        with_speed(clip("ramp", 12, "src", (0, 40)), ramp(1.0, 0.25, 30)),
        EFFECT,
        json!({}),
    );
    assert!(c.len() >= 70, "{}", c.len());
    let state = p.state(std::slice::from_ref(&c));
    let rig = new_rig();
    let go = |span| {
        pump(
            &rig,
            &p,
            &state,
            "ramp",
            Some(span),
            2,
            CancellationToken::new(),
            None,
        )
    };
    let big = go((0, 60)).await.unwrap();
    let (opened, drawn) = (rig.workers_opened(), rig.frames_drawn());
    assert_eq!(drawn, 60);
    let inside = go((10, 20)).await.unwrap();
    assert_eq!(inside, big, "the span inside is read from the big one");
    assert_eq!((rig.workers_opened(), rig.frames_drawn()), (opened, drawn));
    assert_eq!(spans(&p), 1);
    let past = go((50, 70)).await.unwrap();
    assert_ne!(past.file, big.file);
    assert_eq!((past.first, rig.frames_drawn()), (50, drawn + 20));
    assert_eq!(rig.workers_opened(), opened, "the chain's workers are kept");
    assert_eq!(spans(&p), 2);
    let a = rgba_frames(Path::new(&big.file), (W, H));
    let b = rgba_frames(Path::new(&past.file), (W, H));
    let codes = |fs: &[Vec<u8>]| -> Vec<Option<i64>> {
        fs.iter()
            .map(|f| coded(&over_black(f), (120, 200)))
            .collect()
    };
    assert_eq!(codes(&a[50..60]), codes(&b[..10]));
    close(rig).await;
}

/// A reversed clip's span is found again after a render used its reversed intermediate (which touches the file).
#[tokio::test(flavor = "multi_thread")]
async fn a_reversed_clip_is_reused_after_its_intermediate_is_touched() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let c = with_page(
        with_speed(clip("back", 0, "src", (0, 20)), Keyed::Num(-1.0)),
        EFFECT,
        json!({}),
    );
    let state = p.state(std::slice::from_ref(&c));
    let rig = new_rig();
    let first = pump_all(&rig, &p, &state, "back").await;
    let drawn = rig.frames_drawn();
    // Made again from the cache by the next span: its file is touched.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let again = pump_all(&rig, &p, &state, "back").await;
    assert_eq!(again, first);
    assert_eq!(rig.frames_drawn(), drawn);
    close(rig).await;
}

const SCALE: &str =
    "void main() { vec4 c = texture(ovs_input, ovs_uv); ovs_color = vec4(c.rgb * amount, c.a); }";

/// Two clips with the same effect; a setting changed on one makes one new span, and the other is read from the cache.
#[tokio::test(flavor = "multi_thread")]
async fn a_setting_change_renders_only_that_clip() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let settings = json!([{"name": "amount", "kind": "number", "min": 0, "max": 1, "default": 1}]);
    std::fs::write(
        p.dir.join("effects/scale.html"),
        shader_page("Scale", settings, SCALE),
    )
    .unwrap();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let a = |amount: f64| {
        vec![
            with_page(
                clip("a", 0, "src", (0, 15)),
                "effects/scale.html",
                json!({"amount": 1}),
            ),
            with_page(
                clip("b", 15, "src", (20, 35)),
                "effects/scale.html",
                json!({"amount": amount}),
            ),
        ]
    };
    let rig = new_rig();
    let first = p.state(&a(1.0));
    let fa = pump_all(&rig, &p, &first, "a").await;
    let fb = pump_all(&rig, &p, &first, "b").await;
    assert_eq!((spans(&p), rig.frames_drawn()), (2, 30));
    let second = p.state(&a(0.5));
    let ga = pump_all(&rig, &p, &second, "a").await;
    let gb = pump_all(&rig, &p, &second, "b").await;
    assert_eq!(
        ga, fa,
        "the clip whose setting stayed is read from the cache"
    );
    assert_ne!(gb.file, fb.file);
    assert_eq!((spans(&p), rig.frames_drawn()), (3, 45));
    // The new span is the darker one.
    let lit = |f: &EffectFile| {
        let fr = rgba_frames(Path::new(&f.file), (W, H));
        mean(&over_black(&fr[0]), (0, 320), (0, 180))
    };
    let (before, after) = (lit(&fb), lit(&gb));
    assert!((after / before - 0.5).abs() < 0.05, "{before} -> {after}");
    close(rig).await;
}

/// Waits until the cache folder holds nothing: a killed ffmpeg holds its file until it is gone, on a busy GPU for more
/// than twenty seconds. After two minutes, what is left, and whether something still holds it.
async fn cache_empties(p: &Proj) -> Vec<String> {
    for _ in 0..2400 {
        if cache_entries(p).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let dir = effects_dir(&p.dir);
    let state = |n: String| match std::fs::remove_file(dir.join(&n)) {
        Ok(()) => format!("{n}: left behind, nothing holds it"),
        Err(e) => format!("{n}: {e}"),
    };
    cache_entries(p).into_iter().map(state).collect()
}

/// A span cancelled while it is drawn ends `Cancelled` and leaves no file (no span, no temp file, no work folder).
#[tokio::test(flavor = "multi_thread")]
async fn cancel_leaves_no_file() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let state = p.state(&[with_page(clip("c", 0, "src", (0, 64)), EFFECT, json!({}))]);
    let rig = new_rig();
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    let r = pump(
        &rig,
        &p,
        &state,
        "c",
        None,
        2,
        cancel,
        Some(Box::new(move |f| {
            if f > 0.0 {
                c2.cancel();
            }
        })),
    )
    .await;
    assert!(matches!(r, Err(RenderError::Cancelled)), "{r:?}");
    assert!(rig.frames_drawn() > 0 && rig.frames_drawn() < 64);
    assert_eq!(cache_empties(&p).await, Vec::<String>::new());
    close(rig).await;
}

/// An effect that throws on clip frame 5 fails the span naming the effect and the frame, and leaves no file.
#[tokio::test(flavor = "multi_thread")]
async fn a_failing_effect_leaves_no_file() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let page = format!(
        "{}\n<!doctype html><html><head></head><body><script>\nconst ctx = ovs.output.getContext('2d')\novs.onFrame((f) => {{ if (f === 5) throw new Error('broken on purpose'); ctx.clearRect(0, 0, ovs.output.width, ovs.output.height); ctx.drawImage(ovs.input, 0, 0) }})\n</script></body></html>\n",
        header("Broken", json!([]), false)
    );
    std::fs::write(p.dir.join("effects/깨짐 broken.html"), page).unwrap();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let state = p.state(&[with_page(
        clip("c", 0, "src", (0, 30)),
        "effects/깨짐 broken.html",
        json!({}),
    )]);
    let rig = new_rig();
    let r = pump(
        &rig,
        &p,
        &state,
        "c",
        None,
        2,
        CancellationToken::new(),
        None,
    )
    .await;
    match r {
        Err(RenderError::Effect {
            path,
            frame,
            message,
        }) => {
            assert_eq!(path, "effects/깨짐 broken.html");
            assert_eq!(frame, Some(5));
            assert!(message.contains("broken on purpose"), "{message}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(cache_empties(&p).await, Vec::<String>::new());
    close(rig).await;
}

/// A page that reads `effects/data.json` once it loads, and throws on clip frame 3 when it says `fail`.
/// A page that reads `effects/data.json` while it loads: `fail` throws on frame 3; `stall` holds every frame from 2 on
/// (a hold never let go: the frame waits out the hold timeout), so a span cannot end before a cancel lands.
const DATA_PAGE: &str = "const ctx = ovs.output.getContext('2d')\nlet fail = false\nlet stall = false\nconst done = ovs.hold('data')\nfetch(ovs.asset('effects/data.json')).then((r) => r.json()).then((j) => { fail = j.fail; stall = !!j.stall; done() }, () => done())\novs.onFrame((f) => { if (fail && f === 3) throw new Error('told to fail'); if (stall && f >= 2) ovs.hold('stalled until cancelled'); ctx.clearRect(0, 0, ovs.output.width, ovs.output.height); ctx.drawImage(ovs.input, 0, 0) })";

/// A span whose page's own file changed is made again, by a page that read the new file (an idle worker that read the
/// old one is not used); when that fails or is cancelled the old span is never served, and nothing of it is left.
#[tokio::test(flavor = "multi_thread")]
async fn a_rerender_after_a_load_changed_never_serves_the_old_span() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let page = format!(
        "{}\n<!doctype html><html><head></head><body><script>\n{DATA_PAGE}\n</script></body></html>\n",
        header("Data", json!([]), false)
    );
    std::fs::write(p.dir.join("effects/자료 data.html"), page).unwrap();
    let data = p.dir.join("effects/data.json");
    std::fs::write(&data, r#"{"fail": false}"#).unwrap();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let state = p.state(&[with_page(
        clip("c", 0, "src", (0, 20)),
        "effects/자료 data.html",
        json!({}),
    )]);
    let rig = new_rig();
    let first = pump_all(&rig, &p, &state, "c").await;
    assert_eq!(spans(&p), 1);
    // Unchanged: a hit.
    assert_eq!(pump_all(&rig, &p, &state, "c").await, first);

    // The file it read now says fail: made again (same name), by a page that read it, and failing.
    std::fs::write(&data, r#"{"fail": true}"#).unwrap();
    let r = pump(
        &rig,
        &p,
        &state,
        "c",
        None,
        2,
        CancellationToken::new(),
        None,
    )
    .await;
    match r {
        Err(RenderError::Effect { frame, message, .. }) => {
            assert_eq!(frame, Some(3));
            assert!(message.contains("told to fail"), "{message}");
        }
        other => panic!("the old span was served or the error lost: {other:?}"),
    }
    assert_eq!(spans(&p), 0, "{:?}", cache_entries(&p));

    // A good file again, but the render is cancelled once the first frames are drawn: no span either. The page holds
    // every frame from 2 on, so the span cannot end before the cancel lands.
    std::fs::write(&data, r#"{"fail": false, "stall": true}"#).unwrap();
    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    let r = pump(
        &rig,
        &p,
        &state,
        "c",
        None,
        2,
        cancel,
        Some(Box::new(move |f| {
            if f > 0.0 {
                c2.cancel();
            }
        })),
    )
    .await;
    assert!(matches!(r, Err(RenderError::Cancelled)), "{r:?}");
    assert_eq!(cache_empties(&p).await, Vec::<String>::new());
    close(rig).await;
}

/// A page's file that was not there when a span was drawn, or changed while it was drawn, is a new span: neither the
/// span made without it nor the worker that made it is used again.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_came_or_changed_while_a_span_was_drawn_makes_a_new_span() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let page = format!(
        "{}\n<!doctype html><html><head></head><body><script>\n{DATA_PAGE}\n</script></body></html>\n",
        header("Data", json!([]), false)
    );
    std::fs::write(p.dir.join("effects/data.html"), page).unwrap();
    let data = p.dir.join("effects/data.json");
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let state = p.state(&[with_page(
        clip("c", 0, "src", (0, 20)),
        "effects/data.html",
        json!({}),
    )]);
    let rig = new_rig();
    // No file: drawn without it, and a hit while there is none.
    let first = pump_all(&rig, &p, &state, "c").await;
    assert_eq!(pump_all(&rig, &p, &state, "c").await, first);

    // It comes, and changes again while the span is drawn (its pages have read it by then).
    std::fs::write(&data, r#"{"fail": false}"#).unwrap();
    let draw = |progress: Option<ovs_render::effects::SpanProgress>| {
        let none = CancellationToken::new();
        pump(&rig, &p, &state, "c", None, 2, none, progress)
    };
    let once = std::sync::atomic::AtomicBool::new(false);
    let changed = data.clone();
    let drawn = draw(Some(Box::new(move |f| {
        if f > 0.0 && f < 1.0 && !once.swap(true, std::sync::atomic::Ordering::Relaxed) {
            std::fs::write(&changed, r#"{"fail": true}"#).unwrap();
        }
    })))
    .await;
    assert!(drawn.is_ok(), "{drawn:?}");
    assert_eq!(std::fs::read(&data).unwrap(), br#"{"fail": true}"#);
    match draw(None).await {
        Err(RenderError::Effect { message, .. }) => {
            assert!(message.contains("told to fail"), "{message}");
        }
        other => panic!("a span drawn from the old file was served: {other:?}"),
    }
    close(rig).await;
}

/// Clips with the same effect and different settings share its workers; a span of another effect within a budget of two
/// pages closes the idle ones first, and the rig never holds more than two pages.
#[tokio::test(flavor = "multi_thread")]
async fn workers_are_shared_across_settings_and_kept_within_the_budget() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let settings = json!([{"name": "amount", "kind": "number", "min": 0, "max": 1, "default": 1}]);
    std::fs::write(
        p.dir.join("effects/scale.html"),
        shader_page("Scale", settings, SCALE),
    )
    .unwrap();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let state = p.state(&[
        with_page(
            clip("a", 0, "src", (0, 10)),
            "effects/scale.html",
            json!({"amount": 1}),
        ),
        with_page(
            clip("b", 10, "src", (10, 20)),
            "effects/scale.html",
            json!({"amount": 0.5}),
        ),
        with_page(clip("c", 20, "src", (20, 30)), EFFECT, json!({})),
    ]);
    let rig = rig_of(2);
    let go = |id: &'static str| {
        pump(
            &rig,
            &p,
            &state,
            id,
            None,
            4,
            CancellationToken::new(),
            None,
        )
    };
    go("a").await.unwrap();
    assert_eq!((rig.workers_opened(), rig.pages_open()), (2, 2));
    go("b").await.unwrap();
    assert_eq!(
        (rig.workers_opened(), rig.pages_open()),
        (2, 2),
        "the other settings use the same pages"
    );
    go("c").await.unwrap();
    assert_eq!((rig.workers_opened(), rig.pages_open()), (4, 2));
    // Two spans at once within the budget: each gets what is free, waiting when nothing is.
    let state2 = p.state(&[
        with_page(
            clip("a", 0, "src", (30, 40)),
            "effects/scale.html",
            json!({"amount": 0.25}),
        ),
        with_page(clip("c", 10, "src", (40, 50)), EFFECT, json!({})),
    ]);
    let (x, y) = tokio::join!(
        pump(
            &rig,
            &p,
            &state2,
            "a",
            None,
            2,
            CancellationToken::new(),
            None
        ),
        pump(
            &rig,
            &p,
            &state2,
            "c",
            None,
            2,
            CancellationToken::new(),
            None
        ),
    );
    x.unwrap();
    y.unwrap();
    assert!(rig.pages_open() <= 2);
    close(rig).await;
}

/// An image clip through the identity shader is byte for byte its picture, fitted into the frame with clear margins,
/// through the lossless cache (`utvideo`).
#[tokio::test(flavor = "multi_thread")]
async fn identity_on_utvideo_is_byte_exact() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let png = p.dir.join("잡음 noise.png");
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            "nullsrc=s=160x180,format=rgb24,geq=r='random(1)*255':g='random(2)*255':b='random(3)*255'",
            "-frames:v",
            "1",
        ],
        &png,
    )
    .await;
    p.add_asset(asset(
        "img",
        &png.to_string_lossy(),
        AssetKind::Image,
        300,
        (160.0, 180.0),
    ));
    let state = p.state(&[with_page(clip("i", 0, "img", (0, 8)), EFFECT, json!({}))]);
    let rig = new_rig();
    let f = pump_all(&rig, &p, &state, "i").await;
    assert!(f.file.ends_with(".mkv"), "{}", f.file);
    assert_eq!(f.picture, (160.0, 180.0));
    let want = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(&png)
        .args([
            "-vf",
            "format=rgba,pad=320:180:80:0:color=black@0",
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-",
        ])
        .output()
        .unwrap()
        .stdout;
    assert_eq!(want.len(), (W * H * 4) as usize);
    let got = rgba_frames(Path::new(&f.file), (W, H));
    assert_eq!(got.len(), 8);
    for (k, g) in got.iter().enumerate() {
        let diff = g.iter().zip(&want).position(|(a, b)| a != b);
        assert!(
            diff.is_none(),
            "frame {k}: first difference at byte {diff:?}"
        );
    }
    close(rig).await;
}

/// A 24 fps source in the 30 fps project. The whole clip's span (1× and 0.5×) is the plain render's frames. A span
/// decoded on its own (7..14) is what a plain render chunked at the same frame shows: a decode that starts elsewhere
/// lays the 30 fps grid from its own first frame (graph behaviour since stage 2, plain chunks included), so its frames
/// can sit one source frame from the whole clip's. A span inside a cached one is read from it.
#[tokio::test(flavor = "multi_thread")]
async fn a_source_at_another_fps_picks_the_plain_renders_frames() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let src = coded_source_at(&p.dir, "24 coded.mkv", 24).await;
    let mut a = asset("src", &src, AssetKind::Video, 80, (320.0, 180.0));
    a.src_fps = Some(24.0);
    p.add_asset(a);
    let clips = vec![
        clip("one", 0, "src", (0, 40)),
        with_speed(clip("slow", 40, "src", (5, 25)), Keyed::Num(0.5)),
    ];
    let plain = halves(&plain_render(&p, &p.state(&clips)).await);
    // Chunks of 7 frames: one starts at frame 7.
    let chunked = halves(&plain_render_in(&p, &p.state(&clips), 7.0 / 30.0).await);
    let fx: Vec<ClipItem> = clips
        .iter()
        .map(|c| with_page(c.clone(), EFFECT, json!({})))
        .collect();
    let state = p.state(&fx);
    let rig = new_rig();
    let codes = |f: &EffectFile| {
        halves(
            &rgba_frames(Path::new(&f.file), (W, H))
                .iter()
                .map(|f| over_black(f))
                .collect::<Vec<_>>(),
        )
    };
    let go = |id: &'static str, span| {
        pump(
            &rig,
            &p,
            &state,
            id,
            span,
            2,
            CancellationToken::new(),
            None,
        )
    };
    let small = go("one", Some((7, 14))).await.unwrap();
    assert_eq!(codes(&small), chunked[7..14]);
    let whole = go("one", None).await.unwrap();
    assert_ne!(small.file, whole.file);
    assert_eq!(codes(&whole), plain[0..40]);
    let inside = go("one", Some((8, 12))).await.unwrap();
    assert_eq!(inside, small, "the shortest span holding it");
    let inside = go("one", Some((20, 30))).await.unwrap();
    assert_eq!(inside, whole);
    let slow = go("slow", None).await.unwrap();
    let c = &fx[1];
    assert_eq!(
        codes(&slow),
        plain[c.start as usize..(c.start + c.len()) as usize]
    );
    close(rig).await;
}

/// How many pages render at once follows the measured limits (Task 1 and 7).
#[test]
fn effect_pages_follow_the_measured_limits() {
    const GB: u64 = 1 << 30;
    assert_eq!(effect_pages_for(32, Some(64 * GB), 1920, 1080), 6);
    assert_eq!(effect_pages_for(32, Some(64 * GB), 3840, 2160), 4);
    assert_eq!(effect_pages_for(8, Some(64 * GB), 1920, 1080), 2);
    assert_eq!(effect_pages_for(32, Some(4 * GB), 3840, 2160), 2);
    assert_eq!(effect_pages_for(32, None, 1920, 1080), 2);
    assert_eq!(effect_pages_for(0, Some(0), 1920, 1080), 1);
}

fn set_age(file: &Path, secs: u64) {
    let f = std::fs::OpenOptions::new().write(true).open(file).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(secs))
        .unwrap();
}

/// Pruning keeps the spans of clips still on a sequence and the most recently used that fit, drops the oldest past
/// the cap (picture and `.json` together), drops the temp files and work folders of spans that never finished once
/// they are old, leaves young ones alone, and does nothing while a render is live.
#[tokio::test]
async fn prune_keeps_spans_in_use_and_drops_the_oldest_past_the_cap() {
    let tmp = TempDir::new();
    let project = tmp.0.join("정리 prune");
    let dir = effects_dir(&project);
    std::fs::create_dir_all(dir.join(".pump-1-0000")).unwrap();
    let key = |c: char| c.to_string().repeat(64);
    // (key, span, ext, bytes, age in seconds)
    let files = [
        (key('a'), "0-30", "mkv", 400, 5000),
        (key('b'), "0-30", "mkv", 400, 4000),
        (key('c'), "0-30", "mp4", 400, 3000),
        (key('d'), "0-30", "mp4", 400, 2000),
        (key('e'), "0-30", "mkv", 400, 30),
    ];
    for (k, span, ext, bytes, age) in &files {
        for (e, n) in [(*ext, *bytes), ("json", 10)] {
            let f = dir.join(format!("{k}-{span}.{e}"));
            std::fs::write(&f, vec![0u8; n]).unwrap();
            set_age(&f, *age);
        }
    }
    // A picture without its `.json`, old; an old temp file left behind and a young one being written.
    let lone = dir.join(format!("{}-0-9.mkv", key('f')));
    std::fs::write(&lone, b"x").unwrap();
    set_age(&lone, 9000);
    let part = dir.join(format!("{}-0-9.part-1-00000000.mkv", key('g')));
    std::fs::write(&part, b"x").unwrap();
    set_age(&part, 9000);
    let writing = dir.join(format!("{}-0-9.part-1-00000001.mkv", key('h')));
    std::fs::write(&writing, b"x").unwrap();
    let in_use: HashSet<String> = [key('a')].into();

    // A live render: nothing goes.
    prune_effect_cache(&project, &in_use, true).await;
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 14);

    // Room for two spans (820 bytes), the ones in use counted first: a (in use), then the newest, e, stay; d, c and b
    // go. The old temp file goes; the young one and the young work folder stay.
    prune_effect_files(&dir, &in_use, 820, Duration::from_secs(60));
    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    let mut want: Vec<String> = vec![
        ".pump-1-0000".into(),
        writing.file_name().unwrap().to_string_lossy().into_owned(),
    ];
    for (k, span, ext, _, _) in &files {
        if ["a", "e"].contains(&&k[..1]) {
            want.push(format!("{k}-{span}.{ext}"));
            want.push(format!("{k}-{span}.json"));
        }
    }
    want.sort();
    assert_eq!(left, want);
    // Once they are old too, the temp file and the work folder go.
    prune_effect_files(&dir, &in_use, 820, Duration::ZERO);
    assert!(!writing.exists() && !dir.join(".pump-1-0000").exists());
}

/// The cap counts every span, the ones in use too: past it the least recently used in use go as well (a long project's
/// spans in use alone may be tens of GB). A one-frame span (a frame preview's) goes once a longer span of the same key
/// holds its frame; one that is young, or that no span of its key holds, stays.
#[tokio::test]
async fn prune_caps_spans_in_use_too_and_drops_one_frame_spans_a_longer_one_holds() {
    let tmp = TempDir::new();
    let dir = effects_dir(&tmp.0.join("정리 prune"));
    std::fs::create_dir_all(&dir).unwrap();
    let key = |c: char| c.to_string().repeat(64);
    // (key, span, bytes, age in seconds)
    let files = [
        (key('1'), "0-30", 400, 3000),
        (key('2'), "0-30", 400, 1000),
        (key('3'), "0-30", 10, 800),
        (key('3'), "5-6", 10, 700),
        (key('3'), "29-30", 10, 30),
        (key('3'), "40-41", 10, 700),
        (key('4'), "7-8", 10, 700),
    ];
    for (k, span, bytes, age) in &files {
        for (e, n) in [("mkv", *bytes), ("json", 10)] {
            let f = dir.join(format!("{k}-{span}.{e}"));
            std::fs::write(&f, vec![0u8; n]).unwrap();
            set_age(&f, *age);
        }
    }
    let in_use: HashSet<String> = [key('1'), key('2'), key('3')].into();
    prune_effect_files(&dir, &in_use, 600, Duration::from_secs(60));
    let left = |k: char, span: &str| dir.join(format!("{}-{span}.mkv", key(k))).exists();
    assert!(left('2', "0-30"), "the newest in use stays");
    assert!(!left('1', "0-30"), "an older span in use past the cap goes");
    assert!(!dir.join(format!("{}-0-30.json", key('1'))).exists());
    assert!(left('3', "0-30"));
    assert!(
        !left('3', "5-6"),
        "a one-frame span the longer one holds goes"
    );
    assert!(!dir.join(format!("{}-5-6.json", key('3'))).exists());
    assert!(left('3', "29-30"), "young: it stays");
    assert!(left('3', "40-41"), "no span of its key holds it");
    assert!(
        !left('4', "7-8"),
        "not in use, past the cap after the ones in use"
    );
}

/// One frame preview of each of `ats` (frames of `p`'s sequence), all at once, through `rigs`.
async fn frames_at(rigs: &Arc<FrameRig>, p: &Proj, state: &State, ats: &[i64]) -> Vec<usize> {
    let dir_s = p.dir.to_string_lossy().into_owned();
    let calls = ats.iter().map(|&at| {
        let layers = resolve_timeline(
            state,
            p.seq(),
            Range {
                start: at,
                end: at + 1,
            },
            &dir_s,
        )
        .unwrap();
        async move {
            // Cancelled once the frame is done, as the core's request guard does: the pages it opened stay usable.
            let cancel = CancellationToken::new();
            let _done = cancel.clone().drop_guard();
            frame_effect_files(state, p.seq(), &p.dir, &layers, false, &cancel, rigs)
                .await
                .unwrap()
                .0
                .len()
        }
    });
    futures::future::join_all(calls).await
}

/// Frame previews share one rig: four frames drawn at once launch one browser (two at a time, as many pages), which
/// closes once the frames have been idle; a frame of another project never uses that rig but makes its own. A
/// cancelled frame waiting for a permit ends `Cancelled`.
#[tokio::test(flavor = "multi_thread")]
async fn frame_previews_share_one_rig_per_project() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let state = p.state(&[with_page(clip("c", 0, "src", (0, 30)), EFFECT, json!({}))]);
    let rigs = FrameRig::new(2, Duration::from_millis(800));
    assert_eq!(
        frames_at(&rigs, &p, &state, &[1, 5, 9, 13]).await,
        [1, 1, 1, 1]
    );
    assert_eq!(rigs.rigs_made(), 1);
    assert_eq!(
        rigs.open().await,
        Some((p.dir.clone(), true)),
        "one browser, still open"
    );
    // More frames soon after: the same rig.
    assert_eq!(frames_at(&rigs, &p, &state, &[2, 6]).await, [1, 1]);
    assert_eq!(rigs.rigs_made(), 1);
    // Idle: it closes.
    let t = std::time::Instant::now();
    while rigs.open().await.is_some() {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "the idle rig never closed"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Another project: a rig of its own.
    let mut q = Proj::new();
    let src = coded_source(&q.dir, "원본 coded.mkv").await;
    q.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let other = q.state(&[with_page(clip("c", 0, "src", (0, 30)), EFFECT, json!({}))]);
    assert_eq!(frames_at(&rigs, &q, &other, &[3]).await, [1]);
    assert_eq!(rigs.rigs_made(), 2);
    assert_eq!(rigs.open().await.unwrap().0, q.dir);
    assert_eq!(frames_at(&rigs, &p, &state, &[4]).await, [1]);
    assert_eq!(
        rigs.rigs_made(),
        3,
        "back to the first project: never the other's rig"
    );
    // Both permits held: a cancelled frame does not wait.
    let (a, b) = (
        rigs.take(&p.dir, &CancellationToken::new()).await.unwrap(),
        rigs.take(&p.dir, &CancellationToken::new()).await.unwrap(),
    );
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert!(matches!(
        rigs.take(&p.dir, &cancel).await,
        Err(RenderError::Cancelled)
    ));
    drop((a, b));
    // Shut (the core stops): the rig goes at once.
    assert!(rigs.open().await.is_some());
    rigs.shut();
    assert_eq!(rigs.open().await, None);
}

/// A frame preview of frame `at`, dropped (its request went away) once the shared rig counts a page for it: while
/// the browser launches or the page opens.
async fn dropped_while_opening(rigs: &Arc<FrameRig>, p: &Proj, state: &State, at: i64) {
    let (state, seq, dir) = (state.clone(), p.seq().to_string(), p.dir.clone());
    let layers = resolve_timeline(
        &state,
        &seq,
        Range {
            start: at,
            end: at + 1,
        },
        &dir.to_string_lossy(),
    )
    .unwrap();
    let r = rigs.clone();
    let task = tokio::spawn(async move {
        frame_effect_files(
            &state,
            &seq,
            &dir,
            &layers,
            false,
            &CancellationToken::new(),
            &r,
        )
        .await
    });
    let t = std::time::Instant::now();
    while rigs.pages_open().await.unwrap_or(0) == 0 {
        assert!(
            !task.is_finished(),
            "the frame ended before a page was counted"
        );
        assert!(
            t.elapsed() < Duration::from_secs(20),
            "no page was ever counted"
        );
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    task.abort();
    let _ = task.await;
}

/// Frame requests dropped while their page opens (twice, as many as the rig has pages) leave the rig whole: their pages
/// are not counted any more, a third frame draws, and the rig still closes once idle after a dropped last request.
#[tokio::test(flavor = "multi_thread")]
async fn dropped_frame_requests_leave_the_shared_rig_whole() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let state = p.state(&[with_page(clip("c", 0, "src", (0, 30)), EFFECT, json!({}))]);
    let rigs = FrameRig::new(2, Duration::from_millis(800));
    dropped_while_opening(&rigs, &p, &state, 3).await;
    dropped_while_opening(&rigs, &p, &state, 4).await;
    assert_eq!(
        rigs.pages_open().await,
        Some(0),
        "the dropped frames' pages are not counted"
    );
    let drew =
        tokio::time::timeout(Duration::from_secs(60), frames_at(&rigs, &p, &state, &[5])).await;
    assert_eq!(drew.expect("a third frame draws"), [1]);
    assert_eq!(rigs.rigs_made(), 1);
    // A dropped last request: the rig still closes once idle.
    dropped_while_opening(&rigs, &p, &state, 6).await;
    let t = std::time::Instant::now();
    while rigs.open().await.is_some() {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "the idle rig never closed after a dropped request"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Closing the rig after a span is quick: the browser goes and its pages with it, never a page close at a time (in the
/// app, Chrome answered page closes after a render late, 5 s and 1.5 s, and the render sat idle between its effects
/// stage and its chunks for 7 to 26 s). A guard: on this machine's debug build a page close answers at once, so this
/// test passed before the change too; the app measured the change.
#[tokio::test(flavor = "multi_thread")]
async fn closing_the_rig_after_a_span_is_quick() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let c = with_page(clip("c", 0, "src", (0, 12)), EFFECT, json!({}));
    let state = p.state(std::slice::from_ref(&c));
    let rig = new_rig();
    pump(
        &rig,
        &p,
        &state,
        "c",
        None,
        3,
        CancellationToken::new(),
        None,
    )
    .await
    .unwrap();
    assert!(rig.pages_open() >= 2, "{} pages", rig.pages_open());
    let t = std::time::Instant::now();
    close(rig).await;
    let took = t.elapsed();
    assert!(took < Duration::from_secs(3), "closing took {took:?}");
}

/// A span that needs room closes another chain's idle workers (together, so a late page close costs one wait, not one
/// a page) and never goes over the budget. A guard: on this machine page closes answer at once.
#[tokio::test(flavor = "multi_thread")]
async fn making_room_closes_other_chains_idle_workers() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let other = "effects/또 다른 identity.html";
    std::fs::write(p.dir.join(other), shader_page("Other", json!([]), IDENTITY)).unwrap();
    let a = with_page(clip("a", 0, "src", (0, 12)), EFFECT, json!({}));
    let b = with_page(clip("b", 12, "src", (0, 12)), other, json!({}));
    let state = p.state(&[a, b]);
    let rig = rig_of(3);
    pump(
        &rig,
        &p,
        &state,
        "a",
        None,
        3,
        CancellationToken::new(),
        None,
    )
    .await
    .unwrap();
    assert_eq!((rig.workers_opened(), rig.pages_open()), (3, 3));
    let t = std::time::Instant::now();
    pump(
        &rig,
        &p,
        &state,
        "b",
        None,
        3,
        CancellationToken::new(),
        None,
    )
    .await
    .unwrap();
    assert_eq!((rig.workers_opened(), rig.pages_open()), (6, 3));
    assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());
    close(rig).await;
}

// --- Pages drawn at the output size (known issues, 2026-12-18) ------------------------------------------------------

/// The built-in effect pages (OVS's `playbooks/effects`).
const BUILTINS: [&str; 4] = ["glitch", "vignette", "chromatic-aberration", "film-grain"];

/// A `w`×`h` picture full of sharp detail (ffmpeg's `testsrc2`: edges, gradients, text), 20 frames at 30 fps, with an
/// (opaque) alpha plane: its spans are kept losslessly (`utvideo`), so only the pages make the difference.
async fn detailed_source(dir: &Path, (w, h): (u32, u32)) -> String {
    let out = dir.join(format!("자세한 detail {w}.mkv"));
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            &format!("testsrc2=s={w}x{h}:r=30,format=yuva420p"),
            "-frames:v",
            "20",
            "-c:v",
            "ffv1",
        ],
        &out,
    )
    .await;
    out.to_string_lossy().into_owned()
}

/// RGBA frames' PSNR over the colour channels, in dB.
fn psnr(a: &[Vec<u8>], b: &[Vec<u8>]) -> f64 {
    assert_eq!(a.len(), b.len());
    let (mut sum, mut n) = (0.0f64, 0u64);
    for (x, y) in a.iter().zip(b) {
        for (p, q) in x.chunks(4).zip(y.chunks(4)) {
            for c in 0..3 {
                let d = f64::from(p[c]) - f64::from(q[c]);
                sum += d * d;
                n += 1;
            }
        }
    }
    let mse = sum / n as f64;
    10.0 * (255.0f64 * 255.0 / mse).log10()
}

/// Each built-in page drawn at a half and at a third of the project size (a render to a smaller output) looks like the
/// same page drawn at the project size and made smaller, as the graph makes a span smaller (bicubic): PSNR of at least
/// 35 dB over 4 frames of a sharp, detailed picture (`testsrc2`), at each page's default settings and at stronger ones.
/// One exception, measured: the glitch at full strength in 40 bands drawn at a third keeps 30 dB (about 32.5). Its
/// picture arrives made smaller already, so a band's edge mixes the rows of the smaller picture, not the project's.
#[tokio::test(flavor = "multi_thread")]
async fn builtin_pages_drawn_smaller_look_like_the_project_size_made_smaller() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let rig = new_rig();
    let mut report = vec![];
    for (pw, ph) in [(640u32, 360u32), (960, 540)] {
        let mut p = Proj::sized(pw, ph);
        let src = detailed_source(&p.dir, (pw, ph)).await;
        p.add_asset(asset(
            "d",
            &src,
            AssetKind::Video,
            20,
            (f64::from(pw), f64::from(ph)),
        ));
        let scale = 320.0 / f64::from(pw);
        for (name, settings) in BUILTINS.iter().map(|n| (*n, json!({}))).chain([
            ("glitch", json!({"strength": 1, "blocks": 40})),
            ("chromatic-aberration", json!({"amount": 20, "angle": 30})),
            (
                "film-grain",
                json!({"amount": 1, "size": 0.5, "mono": false}),
            ),
        ]) {
            let page = format!("effects/{name}.html");
            std::fs::copy(
                repo_root()
                    .join("playbooks/effects")
                    .join(format!("{name}.html")),
                p.dir.join(&page),
            )
            .unwrap();
            let c = with_page(clip("c", 0, "d", (0, 20)), &page, settings.clone());
            let state = p.state(&[c]);
            let run = |draw| {
                pump_at(
                    &rig,
                    &p,
                    &state,
                    "c",
                    Some((8, 12)),
                    2,
                    CancellationToken::new(),
                    None,
                    draw,
                )
            };
            let full = run((pw, ph, 1.0)).await.unwrap();
            let half = run((320, 180, scale)).await.unwrap();
            assert!(full.file.ends_with(".mkv") && half.file.ends_with(".mkv"));
            // The project-size span made smaller as the graph scales a picture (bicubic), and the smaller span as drawn.
            let want = rgba_frames(Path::new(&full.file), (320, 180));
            let got = rgba_frames(Path::new(&half.file), (320, 180));
            let db = psnr(&want, &got);
            report.push(format!(
                "{pw}x{ph} to 320x180, {name} {settings}: {db:.1} dB"
            ));
            let least = if name == "glitch" && pw == 960 && settings != json!({}) {
                30.0
            } else {
                35.0
            };
            assert!(db >= least, "{}", report.join("; "));
        }
    }
    println!("{}", report.join("\n"));
    close(rig).await;
}

/// The width and height of a video file's picture.
fn picture_size(file: &Path) -> (u32, u32) {
    let r = std::process::Command::new(ovs_media::ffprobe_path().unwrap())
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0",
        ])
        .arg(file)
        .output()
        .unwrap();
    let s = String::from_utf8_lossy(&r.stdout);
    let (w, h) = s.trim().split_once(',').unwrap();
    (w.parse().unwrap(), h.parse().unwrap())
}

/// The picture size of every cached span, sorted.
fn span_sizes(p: &Proj) -> Vec<(u32, u32)> {
    let mut v: Vec<(u32, u32)> = std::fs::read_dir(effects_dir(&p.dir))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|f| f.extension().is_some_and(|x| x == "mkv" || x == "mp4"))
        .map(|f| picture_size(&f))
        .collect();
    v.sort();
    v
}

/// A render to an output smaller than the project (a 360p project at 320×180) draws a clip's pages at the
/// output's size when every page is written for it (it reads `ovs_scale`), and at the project's size when a page works
/// in pixels without it (`ovs_size` alone); the frame preview draws at the project's size whatever the page.
#[tokio::test(flavor = "multi_thread")]
async fn a_smaller_render_draws_pages_at_the_output_size() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::sized(640, 360);
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("v", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let page = |glsl: &str| shader_page("Moved", json!([]), glsl);
    std::fs::write(
        p.dir.join("effects/scaled.html"),
        page("void main() { ovs_color = texture(ovs_input, ovs_uv + vec2(2.0 * ovs_scale, 0.0) / ovs_size); }"),
    )
    .unwrap();
    std::fs::write(
        p.dir.join("effects/pixels.html"),
        page("void main() { ovs_color = texture(ovs_input, ovs_uv + vec2(2.0, 0.0) / ovs_size); }"),
    )
    .unwrap();
    let a = with_page(clip("a", 0, "v", (0, 4)), "effects/scaled.html", json!({}));
    let b = with_page(
        clip("b", 4, "v", (20, 24)),
        "effects/pixels.html",
        json!({}),
    );
    let state = p.state(&[a, b]);
    let out = p.dir.join("작게 small.mp4");
    let (tx, rx) = mpsc::channel(4096);
    drop(rx);
    render_timeline(TimelineRenderReq {
        project_dir: p.dir.clone(),
        state: Arc::new(state.clone()),
        seq_id: p.seq().to_string(),
        preset: small(),
        out_file: out.clone(),
        chunk_sec: Some(60.0),
        cancel: CancellationToken::new(),
        progress: tx,
        runtime_js: ovs_render::scene::scene_runtime_path(),
        range: None,
    })
    .await
    .unwrap();
    assert_eq!(picture_size(&out), (320, 180));
    assert_eq!(span_sizes(&p), [(320, 180), (640, 360)]);
    // The frame preview of the scaled clip: a span of its own at the project's size.
    let rigs = FrameRig::new(1, Duration::from_millis(300));
    frames_at(&rigs, &p, &state, &[2]).await;
    assert_eq!(span_sizes(&p), [(320, 180), (640, 360), (640, 360)]);
}

/// A render at an output size of its own (not the project's, not a preset's) makes spans that count as in use while
/// their clip is on a sequence: past the cap, pruning drops a newer span of a clip that is gone and keeps them.
#[tokio::test(flavor = "multi_thread")]
async fn spans_of_a_render_at_any_size_count_as_in_use() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::sized(640, 360);
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("v", &src, AssetKind::Video, 64, (320.0, 180.0)));
    std::fs::write(
        p.dir.join("effects/scaled.html"),
        shader_page(
            "Moved",
            json!([]),
            "void main() { ovs_color = texture(ovs_input, ovs_uv + vec2(2.0 * ovs_scale, 0.0) / ovs_size); }",
        ),
    )
    .unwrap();
    let a = with_page(clip("a", 0, "v", (0, 4)), "effects/scaled.html", json!({}));
    let state = p.state(&[a]);
    let out = p.dir.join("제 크기 custom.mp4");
    let (tx, rx) = mpsc::channel(4096);
    drop(rx);
    render_timeline(TimelineRenderReq {
        project_dir: p.dir.clone(),
        state: Arc::new(state.clone()),
        seq_id: p.seq().to_string(),
        preset: ovs_render::sized(
            preset("preview").unwrap(),
            Some(270),
            640,
            360,
            ovs_render::Quality::High,
        ),
        out_file: out.clone(),
        chunk_sec: Some(60.0),
        cancel: CancellationToken::new(),
        progress: tx,
        runtime_js: ovs_render::scene::scene_runtime_path(),
        range: None,
    })
    .await
    .unwrap();
    assert_eq!(picture_size(&out), (480, 270));
    assert_eq!(span_sizes(&p), [(480, 270)]);
    let dir = effects_dir(&p.dir);
    let real: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(real.len(), 2, "{real:?}");
    let bytes: u64 = real.iter().map(|f| f.metadata().unwrap().len()).sum();
    for f in &real {
        set_age(f, 3000);
    }
    // A span of a clip no longer on a sequence: as big, and used more recently.
    let gone = "ab".repeat(32);
    let gone_json = dir.join(format!("{gone}-0-20.json"));
    std::fs::write(&gone_json, b"{}").unwrap();
    std::fs::write(
        dir.join(format!("{gone}-0-20.mkv")),
        vec![0u8; bytes as usize - 2],
    )
    .unwrap();
    for f in [gone_json.clone(), dir.join(format!("{gone}-0-20.mkv"))] {
        set_age(&f, 1000);
    }
    let used = ovs_render::effects::effect_spans_in_use(&state, &p.dir).await;
    // Room for one span: the one in use stays.
    prune_effect_files(&dir, &used, bytes, Duration::ZERO);
    assert!(real.iter().all(|f| f.exists()), "{used:?}");
    assert!(!gone_json.exists());
}

/// Measures (prints) what drawing at the output size saves: 60 frames of a 4K clip through built-in pages (the glitch
/// and the vignette, or `OVS_MEASURE_PAGES`, comma separated), drawn at 4K and at 720p (a 720p render of a 4K project),
/// on the GPU when `OVS_SCENE_GPU=1`. A measurement, not a check:
/// `cargo test -p ovs-render --test all measure_output_size_speedup -- --ignored --nocapture`.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn measure_output_size_speedup() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::sized(3840, 2160);
    let src = p.dir.join("4k.mkv");
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=3840x2160:r=30",
            "-frames:v",
            "60",
            "-c:v",
            "ffv1",
        ],
        &src,
    )
    .await;
    p.add_asset(asset(
        "d",
        &src.to_string_lossy(),
        AssetKind::Video,
        60,
        (3840.0, 2160.0),
    ));
    let names: Vec<String> = std::env::var("OVS_MEASURE_PAGES")
        .unwrap_or_else(|_| "glitch,vignette".into())
        .split(',')
        .map(String::from)
        .collect();
    for name in &names {
        std::fs::copy(
            repo_root()
                .join("playbooks/effects")
                .join(format!("{name}.html")),
            p.dir.join(format!("effects/{name}.html")),
        )
        .unwrap();
    }
    let mut c = clip("c", 0, "d", (0, 60));
    c.effects = Some(
        names
            .iter()
            .map(|n| {
                serde_json::from_value(json!({
                    "id": format!("fx-{n}"), "effect": format!("effects/{n}.html"), "on": true, "settings": {}
                }))
                .unwrap()
            })
            .collect(),
    );
    let state = p.state(&[c]);
    for (w, h, scale) in [(3840u32, 2160u32, 1.0), (1280, 720, 1.0 / 3.0)] {
        let pages = ovs_render::effects::default_effect_pages(w, h) as usize;
        let rig = rig_of(pages);
        let t = std::time::Instant::now();
        pump_at(
            &rig,
            &p,
            &state,
            "c",
            None,
            pages,
            CancellationToken::new(),
            None,
            (w, h, scale),
        )
        .await
        .unwrap();
        let s = t.elapsed().as_secs_f64();
        println!(
            "{w}x{h}: 60 frames in {s:.2} s ({:.1} frames a second) on {pages} pages, gpu {}",
            60.0 / s,
            gpu()
        );
        close(rig).await;
    }
}

/// A span that makes room by closing other chains' idle pages never waits for Chrome to answer those closes (it can
/// answer one late, 5 s, the worker's close timeout): they close in the background, at most the budget of them at a
/// time (a span that would start more waits for earlier ones), and none is left open. Chrome's late answer is made
/// here: every close waits 6 s first.
#[tokio::test(flavor = "multi_thread")]
async fn making_room_never_waits_for_a_late_close() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    for (i, name) in ["one", "two", "three"].iter().enumerate() {
        let glsl = format!(
            "void main() {{ ovs_color = texture(ovs_input, ovs_uv) * {}.0 / 3.0; }}",
            i + 1
        );
        std::fs::write(
            p.dir.join(format!("effects/{name}.html")),
            shader_page(name, json!([]), &glsl),
        )
        .unwrap();
    }
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let state = p.state(&[
        with_page(clip("a", 0, "src", (0, 10)), "effects/one.html", json!({})),
        with_page(
            clip("b", 10, "src", (10, 20)),
            "effects/two.html",
            json!({}),
        ),
        with_page(
            clip("c", 20, "src", (20, 30)),
            "effects/three.html",
            json!({}),
        ),
    ]);
    let rig = rig_of(2);
    let late = Duration::from_secs(6);
    rig.delay_closes(late);
    let go = |id: &'static str| {
        pump(
            &rig,
            &p,
            &state,
            id,
            None,
            2,
            CancellationToken::new(),
            None,
        )
    };
    go("a").await.unwrap();
    assert_eq!((rig.pages_open(), rig.pages_closing()), (2, 0));
    // b closes a's two idle pages to make room, and does not wait for them.
    let t = std::time::Instant::now();
    go("b").await.unwrap();
    assert!(t.elapsed() < late, "{:?}", t.elapsed());
    assert_eq!((rig.pages_open(), rig.pages_closing()), (2, 2));
    // c would close b's two as well: four closes outstanding is past the budget, so it waits for a's to end first.
    let t = std::time::Instant::now();
    go("c").await.unwrap();
    assert!(rig.pages_open() <= 2 && rig.pages_closing() <= 2);
    assert!(t.elapsed() < late * 2, "{:?}", t.elapsed());
    // Every close ends; Chrome holds only the pages still open (and its first blank tab).
    let until = std::time::Instant::now() + late * 2;
    while rig.pages_closing() > 0 && std::time::Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(rig.pages_closing(), 0);
    assert_eq!(rig.chrome_pages().await, rig.pages_open() + 1);
    close(rig).await;
}

/// Shut (the core stops) while a frame is being taken (the open-rig slot busy for a moment) still lets the open rig
/// go, browser and all: it waits for the slot (never long: nothing holds it across a wait) rather than skipping.
#[tokio::test(flavor = "multi_thread")]
async fn shut_ends_the_rig_even_while_a_frame_is_taken() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let state = p.state(&[with_page(clip("a", 0, "src", (0, 10)), EFFECT, json!({}))]);
    let rigs = FrameRig::new(1, Duration::from_secs(60));
    assert_eq!(frames_at(&rigs, &p, &state, &[3]).await, [1]);
    assert_eq!(rigs.open().await.map(|o| o.1), Some(true));
    let busy = rigs.hold_slot(Duration::from_millis(500));
    tokio::time::sleep(Duration::from_millis(100)).await;
    rigs.shut();
    busy.join().unwrap();
    assert_eq!(rigs.open().await, None, "the rig went with the shut");
}

/// Pruning never removes a span a render (or a frame) holds, nor one used since pruning looked (a render that started
/// in the same instant): it looks first (`prune_plan`, the timestamps then), and removes each span it picked only if,
/// at that moment, no use holds its key and its files are still old. A render holds every span it places from before
/// it first looks one up until it ends.
#[tokio::test(flavor = "multi_thread")]
async fn pruning_leaves_the_spans_a_render_is_about_to_use() {
    use ovs_render::effects::{SpanHold, prune_plan, prune_remove, spans_held_in};
    let tmp = TempDir::new();
    let dir = effects_dir(&tmp.0.join("정리 prune"));
    std::fs::create_dir_all(&dir).unwrap();
    let key = |c: char| c.to_string().repeat(64);
    for c in ['a', 'b', 'c'] {
        for e in ["mkv", "json"] {
            let f = dir.join(format!("{}-0-30.{e}", key(c)));
            std::fs::write(&f, vec![0u8; 100]).unwrap();
            set_age(&f, 5000);
        }
    }
    let exists = |c: char| dir.join(format!("{}-0-30.mkv", key(c))).exists();
    let age = Duration::from_secs(600);
    // Every span is old and past a cap of nothing: all three are picked.
    let plan = prune_plan(&dir, &HashSet::new(), 0, age);
    assert_eq!(plan.len(), 3);
    // Meanwhile a render holds a's key, and a use touches b's files (a cache hit).
    let mut hold = SpanHold::default();
    hold.hold(&dir, &key('a'));
    assert_eq!(spans_held_in(&dir), 1);
    for e in ["mkv", "json"] {
        set_age(&dir.join(format!("{}-0-30.{e}", key('b'))), 0);
    }
    prune_remove(plan, age);
    assert!(exists('a') && exists('b') && !exists('c'));
    // Let go, a is pruned like any other.
    drop(hold);
    assert_eq!(spans_held_in(&dir), 0);
    prune_effect_files(&dir, &HashSet::new(), 0, age);
    assert!(!exists('a') && exists('b'));

    // A render holds the spans it places while it runs: pruning everything at every step meanwhile (as old as the
    // spans are) never removes one before the chunks have read it, and the render ends with none held.
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    let src = coded_source(&p.dir, "원본 coded.mkv").await;
    p.add_asset(asset("src", &src, AssetKind::Video, 64, (320.0, 180.0)));
    let state = p.state(&[with_page(clip("a", 0, "src", (0, 10)), EFFECT, json!({}))]);
    let (tx, mut rx) = mpsc::channel(4096);
    let effects = effects_dir(&p.dir);
    let pruner = tokio::spawn(async move {
        let mut seen_held = false;
        while let Some(_progress) = rx.recv().await {
            seen_held |= spans_held_in(&effects) > 0;
            let e = effects.clone();
            tokio::task::spawn_blocking(move || {
                prune_effect_files(&e, &HashSet::new(), 0, Duration::ZERO)
            })
            .await
            .unwrap();
        }
        seen_held
    });
    let out = p.dir.join("정리 중 pruned.mp4");
    render_timeline(TimelineRenderReq {
        project_dir: p.dir.clone(),
        state: Arc::new(state.clone()),
        seq_id: p.seq().to_string(),
        preset: small(),
        out_file: out.clone(),
        chunk_sec: Some(5.0 / 30.0),
        cancel: CancellationToken::new(),
        progress: tx,
        runtime_js: ovs_render::scene::scene_runtime_path(),
        range: None,
    })
    .await
    .unwrap();
    assert!(pruner.await.unwrap(), "the render held its spans");
    assert_eq!(spans_held_in(&effects_dir(&p.dir)), 0);
    assert_eq!(rgba_frames(&out, (W, H)).len(), 10);
}

/// A portrait clip in a landscape project through the built-in vignette: the pump tells the page where the picture
/// lies (`ovs_picture`, the rect of conformance/effects/picture.json, as the preview's host does), so the picture's own
/// corners are shaded and the margins around it stay transparent.
#[tokio::test(flavor = "multi_thread")]
async fn the_vignette_follows_a_letterboxed_picture_through_the_pump() {
    prerequisites();
    let _permit = RIGS.acquire().await.unwrap();
    let mut p = Proj::new();
    std::fs::write(
        p.dir.join("effects/vignette.html"),
        std::fs::read_to_string(repo_root().join("playbooks/effects/vignette.html")).unwrap(),
    )
    .unwrap();
    let tall = p.dir.join("세로 grey.mkv");
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=0xc8c8c8:s=90x160:r=30",
            "-frames:v",
            "6",
            "-c:v",
            "ffv1",
        ],
        &tall,
    )
    .await;
    let mut t = asset(
        "tall",
        &tall.to_string_lossy(),
        AssetKind::Video,
        6,
        (90.0, 160.0),
    );
    t.has_audio = false;
    p.add_asset(t);
    let state = p.state(&[with_page(
        clip("tall", 0, "tall", (0, 6)),
        "effects/vignette.html",
        json!({"amount": 0.5}),
    )]);
    let rig = new_rig();
    let span = pump_all(&rig, &p, &state, "tall").await;
    close(rig).await;
    // 90×160 in 320×180: x 109..210, the whole height.
    assert_eq!(
        ovs_render::effects::picture_rect((90, 160), W, H),
        [109, 0, 101, 180]
    );
    let grey = |f: &[u8], x: u32, y: u32| f[((y * W + x) * 4) as usize] as f64;
    for f in rgba_frames(Path::new(&span.file), (W, H)) {
        for (x, y) in [(109, 0), (209, 0), (109, 179), (209, 179)] {
            let k = 1.0 - grey(&f, x, y) / 200.0;
            assert!(
                (0.4..=0.52).contains(&k),
                "the picture's corner ({x}, {y}) is darkened by {k:.3}, not about 0.5"
            );
            assert_eq!(alpha_at(&f, x, y), 255);
        }
        assert!((grey(&f, 160, 90) - 200.0).abs() <= 2.0, "the middle");
        for x in [0, 60, 108, 210, 260, 319] {
            assert_eq!(alpha_at(&f, x, 0), 0, "the margin at x {x}");
            assert_eq!(alpha_at(&f, x, 179), 0, "the margin at x {x}");
        }
    }
}
