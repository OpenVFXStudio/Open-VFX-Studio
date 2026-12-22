//! Task 11: the chunked, resumable timeline render. Ports `packages/render/test/renderTimeline.int.test.ts` (7),
//! `compose.int.test.ts` (1) and `playbook.test.ts` (3: the example list plus one render per example), plus Rust-only
//! checks: an unchanged re-render reuses every chunk, a dropped progress receiver is harmless, a cancelled render
//! leaves no temp files, a scene layer in a timeline, and the loudness of the output.
//!
//! Prerequisites (P24: fail loudly, never skip): ffmpeg/ffprobe (`OVS_FFMPEG`/`OVS_FFPROBE`), a usable H.264 encoder,
//! `tests/fixtures/{bars-5s.mp4,tone-3s.wav}`, the caption font (`OVS_FONT` or malgun.ttf), and for the scene
//! cases the prebuilt scene runtime and chrome-headless-shell.
use ovs_project::{
    Asset, AssetKind, CaptionItem, ClipItem, CreateProjectOpts, DEFAULT_TRANSFORM, Item, Keyed,
    SceneItem, State, Track, TrackKind, create_project,
};
use ovs_render::scene::{
    CancellationToken, SceneRenderReq, bundle_scene, prepare_scene, render_prepared, render_scene,
    sha, stable_stringify,
};
use ovs_render::{
    GraphOptions, PreflightError, Progress, Range, RenderError, RenderOutput, RenderStage,
    TimelineRenderReq, build_graph, chunk_ranges, parse_loudness, part_file, preset,
    render_timeline, resolve_timeline,
};
use serde_json::Map;
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::sync::{Semaphore, mpsc};

/// NVENC sessions and CPU are shared: cap concurrent renders so the suite stays quick and deterministic.
static RENDERS: Semaphore = Semaphore::const_new(2);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

fn fixtures() -> PathBuf {
    repo_root().join("tests/fixtures")
}

fn font() -> String {
    std::env::var("OVS_FONT")
        .ok()
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| "C:/Windows/Fonts/malgun.ttf".into())
}

/// P24: the prerequisites of a real render, checked loudly.
pub(crate) async fn prerequisites() -> String {
    ovs_media::ffmpeg_path().expect("ffmpeg not found: set OVS_FFMPEG");
    ovs_media::ffprobe_path().expect("ffprobe not found: set OVS_FFPROBE");
    for f in ["bars-5s.mp4", "tone-3s.wav"] {
        assert!(
            fixtures().join(f).is_file(),
            "fixture tests/fixtures/{f} missing"
        );
    }
    assert!(
        Path::new(&font()).is_file(),
        "caption font {} missing: set OVS_FONT",
        font()
    );
    let enc = ovs_media::detect_encoders().await.unwrap();
    let h264 = ovs_media::pick_h264(&enc).to_string();
    assert!(!h264.is_empty(), "no usable H.264 encoder on this machine");
    h264
}

pub(crate) struct TempDir(pub(crate) PathBuf);
impl TempDir {
    pub(crate) fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "ovs-t11-{}-{:08x}",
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

pub(crate) fn clip(id: &str, start: i64, asset: &str, out: i64) -> Item {
    Item::Clip(ClipItem {
        id: id.into(),
        start,
        version: 1,
        asset: asset.into(),
        r#in: 0,
        out,
        volume_db: Keyed::Num(0.0),
        transform: DEFAULT_TRANSFORM,
        color: None,
        effects: None,
        mask: None,
        chroma: None,
        shapes: None,
        audio: None,
        linked_to: None,
        link: None,
        speed: None,
        speed_from: None,
        sound: None,
        beats: None,
        speed_cut: None,
        duration: None,
        transition: None,
        fade_in: None,
        fade_out: None,
    })
}

fn asset(id: &str, path: &str, kind: AssetKind, frames: i64) -> Asset {
    let video = kind == AssetKind::Video;
    Asset {
        id: id.into(),
        path: path.into(),
        kind,
        duration_frames: frames,
        src_fps: video.then_some(30.0),
        width: video.then_some(640.0),
        height: video.then_some(360.0),
        has_audio: !video,
        vfr: false,
        proxy: None,
        missing: None,
        meta: Map::new(),
        role: None,
        of: None,
        mask_from_sec: None,
        mask_to_sec: None,
        alpha: None,
    }
}

#[derive(Default)]
struct BuildOpts {
    project_name: Option<&'static str>,
    clips: usize,
    tone: bool,
    tone_clips: usize,
}

pub(crate) struct Built {
    pub(crate) tmp: TempDir,
    pub(crate) project_dir: PathBuf,
    pub(crate) state: State,
    pub(crate) seq_id: String,
}

impl Built {
    fn root(&self) -> &Path {
        &self.tmp.0
    }
    pub(crate) fn render_dir(&self) -> PathBuf {
        let base = self.project_dir.join("cache").join("render");
        let dirs: Vec<PathBuf> = std::fs::read_dir(&base)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(dirs.len(), 1, "one work dir per (output, sequence, preset)");
        dirs[0].clone()
    }
    pub(crate) fn seq_mut(&mut self) -> &mut ovs_project::Sequence {
        self.state.sequences.get_mut(&self.seq_id).unwrap()
    }
}

/// TS `build(opts)`: bars clips on V1 (`media/클립 1.mp4`), an optional tone, short tone placements, one caption.
fn build(o: BuildOpts) -> Built {
    let tmp = TempDir::new();
    let project_dir = tmp.0.join(o.project_name.unwrap_or("proj"));
    std::fs::create_dir_all(project_dir.join("media")).unwrap();
    std::fs::copy(
        fixtures().join("bars-5s.mp4"),
        project_dir.join("media").join("클립 1.mp4"),
    )
    .unwrap();
    std::fs::copy(
        fixtures().join("tone-3s.wav"),
        project_dir.join("media").join("tone.wav"),
    )
    .unwrap();
    let (mut project, mut sequence) = create_project(
        "t",
        CreateProjectOpts {
            fps: Some(30.0),
            ..Default::default()
        },
    );
    project.assets.insert(
        "v".into(),
        asset("v", "media/클립 1.mp4", AssetKind::Video, 150),
    );
    project.assets.insert(
        "a".into(),
        asset("a", "media/tone.wav", AssetKind::Audio, 90),
    );
    for i in 0..o.clips {
        sequence.tracks[0]
            .items
            .push(clip(&format!("c{i}"), i as i64 * 150, "v", 150));
    }
    if o.tone {
        sequence.tracks[1].items.push(clip("m1", 0, "a", 90));
    }
    for i in 0..o.tone_clips {
        sequence.tracks[1]
            .items
            .push(clip(&format!("t{i}"), i as i64 * 30, "a", 30));
    }
    sequence.tracks[2].items.push(Item::Caption(CaptionItem {
        id: "k1".into(),
        start: 0,
        version: 1,
        duration: 60,
        text: "안녕 (1)".into(),
        style: "default".into(),
        look: None,
    }));
    let seq_id = sequence.id.clone();
    Built {
        tmp,
        project_dir,
        state: State::new(project, vec![sequence]),
        seq_id,
    }
}

/// A request with a progress channel whose receiver is drained into `stages` (when given) or dropped.
fn req(
    b: &Built,
    out_file: &Path,
    chunk_sec: f64,
) -> (TimelineRenderReq, mpsc::Receiver<Progress>) {
    let (tx, rx) = mpsc::channel(4096);
    (
        TimelineRenderReq {
            project_dir: b.project_dir.clone(),
            state: Arc::new(b.state.clone()),
            seq_id: b.seq_id.clone(),
            preset: *preset("preview").unwrap(),
            out_file: out_file.to_path_buf(),
            chunk_sec: Some(chunk_sec),
            cancel: CancellationToken::new(),
            progress: tx,
            runtime_js: ovs_render::scene::scene_runtime_path(),
            range: None,
        },
        rx,
    )
}

/// Renders with the progress receiver dropped up front (a caller that does not listen must not break the render).
pub(crate) async fn render(
    b: &Built,
    out_file: &Path,
    chunk_sec: f64,
) -> Result<RenderOutput, RenderError> {
    let _permit = RENDERS.acquire().await.unwrap();
    let (r, rx) = req(b, out_file, chunk_sec);
    drop(rx);
    render_timeline(r).await
}

async fn duration(file: &Path) -> f64 {
    ovs_media::probe(file).await.unwrap().duration_sec
}

/// Integrated loudness and true peak of a file's audio, measured with a loudnorm analysis pass.
async fn loudness(file: &Path) -> (f64, f64) {
    let args: Vec<OsString> = [
        "-hide_banner",
        "-i",
        &file.to_string_lossy(),
        "-vn",
        "-af",
        "loudnorm=I=-14:TP=-1:LRA=11:print_format=json",
        "-f",
        "null",
        "-",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    let out = ovs_media::run(
        &ovs_media::ffmpeg_path().unwrap(),
        &args,
        Default::default(),
    )
    .await
    .unwrap();
    let m = parse_loudness(&out.stderr).expect("loudness measured");
    (m.i, m.tp)
}

fn mtime(p: &Path) -> SystemTime {
    std::fs::metadata(p).unwrap().modified().unwrap()
}

/// Every file (recursively) under `dir` whose name holds `.part-` (a temp output).
fn part_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.to_string_lossy().contains(".part-") {
                out.push(p);
            }
        }
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn renders_a_150_s_timeline_in_5_chunks() {
    prerequisites().await;
    let b = build(BuildOpts {
        clips: 30,
        tone: true,
        ..Default::default()
    });
    let out_file = b.root().join("out.mp4");
    let (r, mut rx) = req(&b, &out_file, 30.0);
    let stages = tokio::spawn(async move {
        let mut s = HashSet::new();
        let mut last = 0.0f64;
        // The whole render by its work: only ever forward, ending whole.
        let mut overall = 0.0f64;
        while let Some(p) = rx.recv().await {
            assert!((0.0..=1.0).contains(&p.frac), "frac {}", p.frac);
            assert!(p.overall + 1e-12 >= overall, "{p:?} after {overall}");
            overall = p.overall;
            s.insert(p.stage);
            if p.stage == RenderStage::Video {
                last = p.frac;
            }
        }
        assert_eq!(overall, 1.0);
        (s, last)
    });
    let r = {
        let _permit = RENDERS.acquire().await.unwrap();
        render_timeline(r).await.unwrap()
    };
    assert_eq!(r.chunks, 5);
    assert_eq!(r.resumed, 0);
    assert_eq!(r.out_file, out_file);
    let p = ovs_media::probe(&r.out_file).await.unwrap();
    assert!((p.duration_sec - 150.0).abs() < 0.1, "{}", p.duration_sec);
    assert!(p.has_audio);
    assert_eq!((p.width, p.height), (Some(960), Some(540)));
    let (stages, last_video) = stages.await.unwrap();
    for s in [RenderStage::Video, RenderStage::Audio, RenderStage::Mux] {
        assert!(stages.contains(&s), "{s:?} missing from {stages:?}");
    }
    assert_eq!(last_video, 1.0);
    // R22: two-pass loudnorm to -14 LUFS / -1 dBTP.
    let (i, tp) = loudness(&r.out_file).await;
    println!("loudness of the 150 s render: I={i} LUFS, TP={tp} dBTP");
    assert!((i + 14.0).abs() < 1.0, "integrated loudness {i}");
    assert!(tp <= -0.5, "true peak {tp}");
}

#[tokio::test(flavor = "multi_thread")]
async fn resumes_an_aborted_render_without_redoing_finished_chunks() {
    prerequisites().await;
    let b = build(BuildOpts {
        clips: 30,
        ..Default::default()
    });
    let out_file = b.root().join("out.mp4");
    let (r, mut rx) = req(&b, &out_file, 30.0);
    let cancel = r.cancel.clone();
    let watcher = tokio::spawn(async move {
        while let Some(p) = rx.recv().await {
            if p.stage == RenderStage::Video && p.frac >= 2.0 / 5.0 - 1e-9 {
                cancel.cancel();
            }
        }
    });
    let err = {
        let _permit = RENDERS.acquire().await.unwrap();
        render_timeline(r).await.unwrap_err()
    };
    watcher.await.unwrap();
    assert!(matches!(err, RenderError::Cancelled), "{err:?}");
    assert_eq!(err.code(), "Aborted");
    assert!(err.to_string().to_lowercase().contains("abort"));
    assert!(!out_file.exists());
    // The killed ffmpeg releases its temp chunk; the guard removes it (retrying while Windows holds the file).
    let mut left = part_files(b.root());
    for _ in 0..100 {
        if left.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        left = part_files(b.root());
    }
    assert!(left.is_empty(), "temp outputs left behind: {left:?}");

    let r = render(&b, &out_file, 30.0).await.unwrap();
    println!("after abort: {} of {} chunks resumed", r.resumed, r.chunks);
    assert!(r.resumed >= 2, "resumed {}", r.resumed);
    assert_eq!(r.chunks, 5);
    assert!((duration(&r.out_file).await - 150.0).abs() < 0.1);
}

fn covers(ranges: &[Range], total: i64) {
    assert_eq!(ranges.first().map(|r| r.start), Some(0), "{ranges:?}");
    assert_eq!(ranges.last().map(|r| r.end), Some(total), "{ranges:?}");
    for w in ranges.windows(2) {
        assert_eq!(w[0].end, w[1].start, "{ranges:?}");
    }
}

fn layers_in(r: &Range, spans: &[(i64, i64)]) -> usize {
    spans
        .iter()
        .filter(|(s, e)| *s < r.end && *e > r.start)
        .count()
}

#[test]
fn chunks_keep_their_length_when_the_timeline_is_light() {
    let spans = [(0, 900), (900, 1800), (100, 200)];
    let r = chunk_ranges(4000, 1800, &spans, 32, 30);
    assert_eq!(
        r.iter().map(|r| (r.start, r.end)).collect::<Vec<_>>(),
        vec![(0, 1800), (1800, 3600), (3600, 4000)]
    );
}

#[test]
fn a_dense_stretch_is_cut_into_shorter_chunks_with_few_layers_each() {
    // A blur every 18 frames, 30 frames long (a name followed across a montage): about 100 layers in one chunk,
    // which an ffmpeg graph runs far slower than the same layers spread over short chunks.
    let spans: Vec<(i64, i64)> = (0..100).map(|k| (k * 18, k * 18 + 30)).collect();
    let r = chunk_ranges(1800, 1800, &spans, 32, 30);
    covers(&r, 1800);
    assert!(r.len() > 1, "{r:?}");
    for c in &r {
        assert!(
            layers_in(c, &spans) <= 32,
            "{c:?} holds {}",
            layers_in(c, &spans)
        );
    }
}

#[test]
fn a_chunk_is_never_cut_below_the_shortest_length() {
    // 100 layers on the same ten frames cannot be spread out: cutting stops at the shortest chunk.
    let spans: Vec<(i64, i64)> = (0..100).map(|_| (500, 510)).collect();
    let r = chunk_ranges(1800, 1800, &spans, 32, 30);
    covers(&r, 1800);
    assert!(r.iter().all(|c| c.end - c.start >= 30), "{r:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn re_renders_with_a_different_chunk_sec_hash_mismatch_path_and_keeps_durations_right() {
    prerequisites().await;
    let b = build(BuildOpts {
        clips: 8,
        ..Default::default()
    });
    let out_file = b.root().join("out.mp4");
    let r1 = render(&b, &out_file, 30.0).await.unwrap();
    assert_eq!(r1.chunks, 2);
    let r2 = render(&b, &out_file, 20.0).await.unwrap();
    assert_eq!(r2.chunks, 2);
    assert_eq!(r2.resumed, 0);
    let r3 = render(&b, &out_file, 7.0).await.unwrap();
    assert_eq!(r3.chunks, 6);
    assert_eq!(r3.resumed, 0);
    for r in [r1, r2, r3] {
        assert!((duration(&r.out_file).await - 40.0).abs() < 0.1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn i7_an_edit_in_the_last_chunk_re_renders_only_that_chunk() {
    prerequisites().await;
    let mut b = build(BuildOpts {
        clips: 4,
        ..Default::default()
    });
    let out_file = b.root().join("out.mp4");
    let r1 = render(&b, &out_file, 5.0).await.unwrap();
    assert_eq!(r1.chunks, 4);
    assert_eq!(r1.resumed, 0);

    // Rust-only: an unchanged timeline reuses every chunk (no chunk file is rewritten).
    let dir = b.render_dir();
    let chunk = |i: usize| dir.join(format!("chunk-{i:04}.mp4"));
    let before: Vec<SystemTime> = (1..=4).map(|i| mtime(&chunk(i))).collect();
    let again = render(&b, &out_file, 5.0).await.unwrap();
    assert_eq!((again.chunks, again.resumed), (4, 4));
    assert_eq!(
        (1..=4).map(|i| mtime(&chunk(i))).collect::<Vec<_>>(),
        before
    );

    for it in b.seq_mut().tracks[0].items.iter_mut() {
        if let Item::Clip(c) = it
            && c.id == "c3"
        {
            c.version = 2;
            c.transform.scale = Keyed::Num(0.5);
        }
    }
    let r2 = render(&b, &out_file, 5.0).await.unwrap();
    assert_eq!(r2.chunks, 4);
    assert_eq!(r2.resumed, 3);
    println!(
        "I7: unchanged re-render resumed {}/4; after the edit resumed {}/4",
        again.resumed, r2.resumed
    );
    // Counted on disk: chunks 1-3 untouched, only chunk 4 rewritten.
    let after: Vec<SystemTime> = (1..=4).map(|i| mtime(&chunk(i))).collect();
    assert_eq!(&after[..3], &before[..3]);
    assert_ne!(after[3], before[3]);
    assert!((duration(&r2.out_file).await - 20.0).abs() < 0.1);
}

/// What a power cut leaves of a file whose bytes never reached the disk: its name, length and time, and zeros.
fn zero(file: &Path) {
    let m = std::fs::metadata(file).unwrap();
    std::fs::write(file, vec![0u8; m.len() as usize]).unwrap();
    let f = std::fs::OpenOptions::new().write(true).open(file).unwrap();
    f.set_modified(m.modified().unwrap()).unwrap();
}

/// The render's manifest as an OVS that did not flush its files wrote it: no piece's `whole`.
fn before_flushing(manifest: &Path) {
    let mut m: serde_json::Value =
        serde_json::from_slice(&std::fs::read(manifest).unwrap()).unwrap();
    let mut noted = 0;
    let mut forget = |e: &mut serde_json::Value| {
        noted += i32::from(e.as_object_mut().unwrap().remove("whole").is_some());
    };
    m["chunks"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .for_each(&mut forget);
    m["audioSlices"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .for_each(&mut forget);
    forget(&mut m["audio"]);
    println!("{noted} pieces were noted whole");
    std::fs::write(manifest, m.to_string()).unwrap();
}

/// Frames of the video, and its sound: seconds, and mean volume in dB.
async fn lengths(file: &Path) -> (u64, f64, f64) {
    let ffmpeg = ovs_media::ffmpeg_path().unwrap();
    let out = std::process::Command::new(ffmpeg)
        .args(["-hide_banner", "-i"])
        .arg(file)
        .args(["-map", "0:a", "-f", "s16le", "-ac", "1", "-ar", "8000", "-"])
        .output()
        .unwrap()
        .stdout;
    let s: Vec<f64> = out
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| f64::from(i16::from_le_bytes(*b)) / 32768.0)
        .collect();
    let rms = (s.iter().map(|v| v * v).sum::<f64>() / s.len().max(1) as f64).sqrt();
    let frames = ovs_media::frame_count(file).await.unwrap();
    (
        frames,
        s.len() as f64 / 8000.0,
        20.0 * rms.max(1e-9).log10(),
    )
}

/// A piece kept from an earlier render that a power cut emptied, or that has frames missing, is made again; the whole
/// ones are used.
#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_piece_of_an_earlier_render_is_made_again() {
    prerequisites().await;
    let b = build(BuildOpts {
        clips: 4,
        tone_clips: 20,
        ..Default::default()
    });
    let out_file = b.root().join("out.mp4");
    let first = render(&b, &out_file, 5.0).await.unwrap();
    let (frames, secs, loud) = lengths(&first.out_file).await;
    assert_eq!((first.chunks, frames), (4, 600));
    assert!((secs - 20.0).abs() < 0.1, "{secs}");

    let dir = b.render_dir();
    let manifest = dir.join("manifest.json");
    let same = async |r: &RenderOutput, resumed: u32, what: &str| {
        let (f, s, l) = lengths(&r.out_file).await;
        assert_eq!((f, r.resumed), (600, resumed), "{what}");
        assert!(
            (s - secs).abs() < 0.05 && (l - loud).abs() < 0.5,
            "{what}: {s} s, {l} dB"
        );
    };
    // Kept by an OVS that did not flush: pictures are counted once, sound (which could be zeros) is made again.
    before_flushing(&manifest);
    zero(&dir.join("chunk-0002.mp4"));
    zero(&dir.join("audio-0003.wav"));
    zero(&dir.join("audio.m4a"));
    let r = render(&b, &out_file, 5.0).await.unwrap();
    same(&r, 3, "zeroed").await;
    // Counted now, so not again: every piece is noted whole.
    let m = std::fs::read_to_string(&manifest).unwrap();
    assert_eq!(m.matches("\"whole\"").count(), 9, "{m}");

    // A chunk with frames missing, and a slice cut short.
    let short = b.root().join("short.mp4");
    let chunk = dir.join("chunk-0003.mp4");
    let from = chunk.to_str().unwrap();
    ffmpeg_make(&["-i", from, "-c", "copy", "-frames:v", "100"], &short).await;
    std::fs::copy(&short, &chunk).unwrap();
    let slice = dir.join("audio-0001.wav");
    let wav = std::fs::read(&slice).unwrap();
    std::fs::write(&slice, &wav[..wav.len() / 2]).unwrap();
    std::fs::remove_file(dir.join("audio.m4a")).unwrap();
    let r = render(&b, &out_file, 5.0).await.unwrap();
    same(&r, 3, "cut short").await;
    same(
        &render(&b, &out_file, 5.0).await.unwrap(),
        4,
        "nothing damaged",
    )
    .await;
}

/// A piece damaged with nothing to show it: the video that comes out short is not called done, and its pieces are
/// forgotten, so the next render makes them again.
#[tokio::test(flavor = "multi_thread")]
async fn a_video_that_comes_out_short_fails_the_render() {
    prerequisites().await;
    let b = build(BuildOpts {
        clips: 2,
        ..Default::default()
    });
    let out_file = b.root().join("out.mp4");
    let first = render(&b, &out_file, 5.0).await.unwrap();
    zero(&b.render_dir().join("chunk-0002.mp4"));
    let e = render(&b, &out_file, 5.0).await.unwrap_err().to_string();
    assert!(e.contains("150 of its 300 frames"), "{e}");
    let videos = std::fs::read_dir(b.root()).unwrap().flatten();
    let videos: Vec<_> = videos
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|x| x == "mp4"))
        .collect();
    assert_eq!(videos, [first.out_file], "no short video is left");
    let r = render(&b, &out_file, 5.0).await.unwrap();
    assert_eq!((r.resumed, lengths(&r.out_file).await.0), (0, 300));
}

#[tokio::test(flavor = "multi_thread")]
async fn renders_audio_from_many_placements_across_several_slices() {
    prerequisites().await;
    let b = build(BuildOpts {
        tone_clips: 60,
        ..Default::default()
    });
    let r = render(&b, &b.root().join("out.mp4"), 10.0).await.unwrap();
    assert_eq!(r.chunks, 6);
    let p = ovs_media::probe(&r.out_file).await.unwrap();
    assert!((p.duration_sec - 60.0).abs() < 0.15, "{}", p.duration_sec);
    assert!(p.has_audio);
}

const PLAIN_SCENE: &str = r#"<!doctype html>
<html><body style="margin:0;background:transparent">
<div id="box" style="width:100px;height:100px;background:red"></div>
<script>
  window.__ovs = {
    ready: Promise.resolve(),
    durationInFrames: 30,
    seek: async (f) => { document.getElementById('box').style.marginLeft = f * 10 + 'px' },
    setProps: async () => {},
  }
</script>
</body></html>
"#;

/// Review Focus 2: the project lives under `내 영상 프로젝트`; a scene layer is rendered in Chrome on the way.
#[tokio::test(flavor = "multi_thread")]
async fn renders_in_a_project_dir_with_spaces_and_korean_and_never_overwrites_the_output() {
    prerequisites().await;
    let mut b = build(BuildOpts {
        project_name: Some("내 영상 프로젝트"),
        clips: 2,
        tone: true,
        ..Default::default()
    });
    let scene = b.project_dir.join("scenes").join("box.html");
    std::fs::create_dir_all(scene.parent().unwrap()).unwrap();
    std::fs::write(&scene, PLAIN_SCENE).unwrap();
    b.seq_mut().tracks.push(Track {
        id: "t_v2".into(),
        kind: TrackKind::Video,
        name: "V2".into(),
        muted: false,
        locked: false,
        solo: false,
        ripple: true,
        height: None,
        color: None,
        group: None,
        volume_db: None,
        pan: None,
        duck: None,
        look: None,
        items: vec![Item::Scene(SceneItem {
            id: "s1".into(),
            start: 0,
            version: 1,
            src: "scenes/box.html".into(),
            r#in: 0,
            duration: 30,
            props: Map::new(),
            transform: DEFAULT_TRANSFORM,
            transition: None,
            fade_in: None,
            fade_out: None,
            shapes: None,
        })],
    });
    let out_file = b.root().join("out.mp4");
    std::fs::write(&out_file, "existing").unwrap();
    let r = render(&b, &out_file, 5.0).await.unwrap();
    assert_eq!(r.out_file, b.root().join("out-2.mp4"));
    assert_eq!(std::fs::read_to_string(&out_file).unwrap(), "existing");
    assert!((duration(&r.out_file).await - 10.0).abs() < 0.1);
    assert_eq!(r.chunks, 2);
    // The scene went through the scene cache inside the project.
    let scenes: Vec<_> = std::fs::read_dir(b.project_dir.join("cache").join("scenes"))
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "mov"))
        .collect();
    assert_eq!(scenes.len(), 1);
    let r3 = render(&b, &out_file, 5.0).await.unwrap();
    assert_eq!(r3.out_file, b.root().join("out-3.mp4"));
    assert_eq!(r3.resumed, 2);
}

/// Puts scene items of `scenes/box.html` (30 frames each) on a new track, writing the file; returns its path.
fn add_scenes(b: &mut Built, starts: &[i64]) -> PathBuf {
    let scene = b.project_dir.join("scenes").join("box.html");
    std::fs::create_dir_all(scene.parent().unwrap()).unwrap();
    std::fs::write(&scene, PLAIN_SCENE).unwrap();
    let items = starts
        .iter()
        .enumerate()
        .map(|(i, &start)| {
            Item::Scene(SceneItem {
                id: format!("s{i}"),
                start,
                version: 1,
                src: "scenes/box.html".into(),
                r#in: 0,
                duration: 30,
                props: Map::new(),
                transform: DEFAULT_TRANSFORM,
                transition: None,
                fade_in: None,
                fade_out: None,
                shapes: None,
            })
        })
        .collect();
    b.seq_mut().tracks.push(Track {
        id: "t_v2".into(),
        kind: TrackKind::Video,
        name: "V2".into(),
        muted: false,
        locked: false,
        solo: false,
        ripple: true,
        height: None,
        color: None,
        group: None,
        volume_db: None,
        pan: None,
        duck: None,
        look: None,
        items,
    });
    scene
}

/// 120 grey pictures (30 fps, 320×180) as two joined H.264 parts, frame N with the level 2 N, the second part tagged
/// with another colour matrix: what a file joined from separately encoded parts can look like (OVS's own renders did).
async fn retagged(dir: &Path) -> PathBuf {
    let enc = ovs_media::detect_encoders().await.unwrap().h264;
    let mut both = Vec::new();
    for (first, tag) in [(0, "2"), (60, "6")] {
        let part = dir.join(format!("{first}.h264"));
        let ramp = format!("color=black:s=320x180:r=30,format=gray,geq=lum='(N+{first})*2'");
        let tags = format!(
            "h264_metadata=colour_primaries={tag}:transfer_characteristics={tag}:matrix_coefficients={tag}"
        );
        ffmpeg_make(
            &[
                "-f",
                "lavfi",
                "-i",
                &ramp,
                "-frames:v",
                "60",
                "-c:v",
                &enc,
                "-bf",
                "0",
                "-b:v",
                "2M",
                "-pix_fmt",
                "yuv420p",
                "-bsf:v",
                &tags,
            ],
            &part,
        )
        .await;
        both.extend(std::fs::read(&part).unwrap());
    }
    let joined = dir.join("joined.h264");
    std::fs::write(&joined, both).unwrap();
    let out = dir.join("retagged 이음.mp4");
    ffmpeg_make(
        &[
            "-framerate",
            "30",
            "-i",
            joined.to_str().unwrap(),
            "-c",
            "copy",
            // Every frame's time said here: raw H.264 has none, and what is guessed differs by encoder.
            "-bsf:v",
            "setts=ts=N/(30*TB):duration=1/(30*TB)",
        ],
        &out,
    )
    .await;
    out
}

/// A scene whose picture is a grey square in the middle, its level 2 N on frame N.
const RAMP_SCENE: &str = r#"<!doctype html>
<html><body style="margin:0;background:transparent">
<div id="box" style="position:absolute;left:40%;top:40%;width:20%;height:20%"></div>
<script>
  window.__ovs = {
    ready: Promise.resolve(),
    durationInFrames: 120,
    seek: async (f) => { document.getElementById('box').style.background = `rgb(${f * 2},${f * 2},${f * 2})` },
    setProps: async () => {},
  }
</script>
</body></html>
"#;

/// Found on an IRL Tonight Short: the colour tag of the clip under its captions scene changes part-way, ffmpeg rebuilt
/// the whole filter graph there, and the scene ran ahead and then ran out. The render said done.
#[tokio::test(flavor = "multi_thread")]
async fn a_source_whose_colour_tag_changes_part_way_keeps_every_layer_in_time() {
    prerequisites().await;
    let mut b = build(BuildOpts::default());
    let joined = retagged(b.root()).await;
    let mut a = asset("joined", joined.to_str().unwrap(), AssetKind::Video, 120);
    (a.width, a.height) = (Some(320.0), Some(180.0));
    b.state.project.assets.insert("joined".into(), a);
    let scene = b.project_dir.join("scenes").join("ramp.html");
    std::fs::create_dir_all(scene.parent().unwrap()).unwrap();
    std::fs::write(&scene, RAMP_SCENE).unwrap();
    let above = Item::Scene(SceneItem {
        id: "above".into(),
        start: 0,
        version: 1,
        src: "scenes/ramp.html".into(),
        r#in: 0,
        duration: 120,
        props: Map::new(),
        transform: DEFAULT_TRANSFORM,
        transition: None,
        fade_in: None,
        fade_out: None,
        shapes: None,
    });
    b.seq_mut().tracks = vec![
        video_track("v1", vec![clip("under", 0, "joined", 120)]),
        video_track("v2", vec![above]),
    ];
    let r = render(&b, &b.root().join("out.mp4"), 60.0).await.unwrap();

    for (layer, at) in [("above", "crop=8:8"), ("under", "crop=8:8:8:8")] {
        let raw = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
            .args(["-v", "error", "-i"])
            .arg(&r.out_file)
            .args([
                "-vf",
                &format!("{at},scale=1:1"),
                "-f",
                "rawvideo",
                "-pix_fmt",
                "gray",
                "-",
            ])
            .output()
            .unwrap()
            .stdout;
        assert_eq!(raw.len(), 120);
        let shown: Vec<i64> = raw
            .iter()
            .map(|&g| (g as f64 / 2.0).round() as i64)
            .collect();
        assert!(
            shown
                .iter()
                .enumerate()
                .all(|(n, s)| (n as i64 - s).abs() <= 3),
            "each frame of the layer {layer}, as shown: {shown:?}"
        );
    }
}

/// The same for sound cannot be kept whole by ffmpeg: the render says so instead of giving a file with its sound in
/// the wrong places.
#[tokio::test(flavor = "multi_thread")]
async fn a_source_whose_sound_changes_format_part_way_fails_the_render() {
    prerequisites().await;
    let mut b = build(BuildOpts::default());
    let mut joined = Vec::new();
    for ch in ["1", "2"] {
        let part = b.root().join(format!("{ch}.aac"));
        ffmpeg_make(
            &[
                "-f",
                "lavfi",
                "-i",
                "sine=f=440:r=48000:d=2",
                "-ac",
                ch,
                "-c:a",
                "aac",
                "-f",
                "adts",
            ],
            &part,
        )
        .await;
        joined.extend(std::fs::read(&part).unwrap());
    }
    let raw = b.root().join("joined.aac");
    std::fs::write(&raw, joined).unwrap();
    let src = b.root().join("mono then stereo.mka");
    ffmpeg_make(&["-i", raw.to_str().unwrap(), "-c", "copy"], &src).await;
    let toned = TempDir::new();
    let beep = tone(&toned, "beep.wav", 880, 4).await;
    for (id, file) in [("joined", src.to_str().unwrap()), ("beep", &beep)] {
        b.state
            .project
            .assets
            .insert(id.into(), asset(id, file, AssetKind::Audio, 120));
    }
    b.seq_mut().tracks = vec![
        audio_track("a1", vec![clip("under", 0, "joined", 115)]),
        audio_track("a2", vec![clip("late", 90, "beep", 25)]),
    ];
    let e = render(&b, &b.root().join("out.mp4"), 60.0)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("changes its format part-way"), "{e}");
}

/// A cached scene file with frames missing (the disk filled up, an ffmpeg that lost one) is drawn again, never shown.
#[tokio::test(flavor = "multi_thread")]
async fn a_cached_scene_with_frames_missing_is_drawn_again() {
    prerequisites().await;
    let mut b = build(BuildOpts {
        clips: 1,
        ..Default::default()
    });
    add_scenes(&mut b, &[0]);
    let out_file = b.root().join("out.mp4");
    assert_eq!(render(&b, &out_file, 60.0).await.unwrap().scenes_drawn, 1);
    let cached: Vec<PathBuf> = std::fs::read_dir(b.project_dir.join("cache").join("scenes"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "mov"))
        .collect();
    assert_eq!(cached.len(), 1);
    let short = b.root().join("short.mov");
    ffmpeg_make(
        &[
            "-i",
            cached[0].to_str().unwrap(),
            "-c",
            "copy",
            "-frames:v",
            "20",
        ],
        &short,
    )
    .await;
    std::fs::copy(&short, &cached[0]).unwrap();
    let r = render(&b, &out_file, 60.0).await.unwrap();
    assert_eq!((r.scenes_drawn, r.scenes_cached), (1, 0));
    assert_eq!(ovs_media::frame_count(&cached[0]).await.unwrap(), 30);
}

/// One HTML scene: drawn, then taken from the cache with no browser launched, then drawn again once its file changes.
#[tokio::test(flavor = "multi_thread")]
async fn a_cached_scene_is_not_drawn_again_until_its_file_changes() {
    prerequisites().await;
    let mut b = build(BuildOpts {
        clips: 1,
        ..Default::default()
    });
    let scene = add_scenes(&mut b, &[0]);
    let out_file = b.root().join("out.mp4");
    let seen = |r: &RenderOutput| (r.scenes_drawn, r.scenes_cached, r.browser_launched);

    let r = render(&b, &out_file, 60.0).await.unwrap();
    assert_eq!(seen(&r), (1, 0, true));
    let r = render(&b, &out_file, 60.0).await.unwrap();
    assert_eq!(seen(&r), (0, 1, false));
    std::fs::write(
        &scene,
        format!(
            "{PLAIN_SCENE}<!-- edited -->
"
        ),
    )
    .unwrap();
    let r = render(&b, &out_file, 60.0).await.unwrap();
    assert_eq!(seen(&r), (1, 0, true));
    assert!((duration(&r.out_file).await - 5.0).abs() < 0.1);
}

/// A file the scene loads that is not part of its bundle (here a style sheet beside a single-file scene; equally a
/// shared script or a project image) edited on disk: the next render draws the scene again and re-renders the chunk
/// that shows it, instead of reusing the cached frames of the old file.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_the_scene_loads_changed_on_disk_draws_it_again() {
    prerequisites().await;
    let mut b = build(BuildOpts {
        clips: 1,
        ..Default::default()
    });
    let scene = add_scenes(&mut b, &[0]);
    std::fs::write(
        &scene,
        PLAIN_SCENE.replace(
            "<html>",
            "<html><head><link rel=\"stylesheet\" href=\"/scenes/box.css\"></head>",
        ),
    )
    .unwrap();
    let css = scene.with_file_name("box.css");
    std::fs::write(&css, "#box { background: blue !important }").unwrap();
    let out_file = b.root().join("out.mp4");
    let seen = |r: &RenderOutput| (r.scenes_drawn, r.scenes_cached, r.resumed);

    let r = render(&b, &out_file, 60.0).await.unwrap();
    assert_eq!(seen(&r), (1, 0, 0));
    let r = render(&b, &out_file, 60.0).await.unwrap();
    assert_eq!(seen(&r), (0, 1, 1));
    std::fs::write(&css, "#box { background: lime !important }").unwrap();
    let r = render(&b, &out_file, 60.0).await.unwrap();
    assert_eq!(seen(&r), (1, 0, 0));
}

/// `prepare_scene` + `render_prepared` name the cache file as `render_scene` always has (the TS key):
/// sha(bundle hash, stable props, fps, output size, layout size, length, frame range).
#[tokio::test(flavor = "multi_thread")]
async fn prepared_scenes_keep_the_scene_cache_key() {
    let runtime = ovs_render::scene::scene_runtime_path();
    let tmp = TempDir::new();
    let proj = tmp.0.join("p");
    std::fs::create_dir_all(proj.join("scenes")).unwrap();
    std::fs::write(proj.join("scenes").join("box.html"), PLAIN_SCENE).unwrap();
    let props = serde_json::json!({"b": 1, "a": "x"});
    let req = || {
        let mut r = SceneRenderReq::new(&proj, "scenes/box.html", 30.0, 640, 360, 10);
        r.props = props.clone();
        r.runtime_js = Some(runtime.clone());
        r
    };
    let p = prepare_scene(req()).await.unwrap();
    assert!(!p.is_cached().await);
    let out = render_prepared(p).await.unwrap();
    assert!(!out.cached);

    let bundle = bundle_scene(&proj, "scenes/box.html", &runtime)
        .await
        .unwrap();
    let parts = [
        bundle.hash.clone(),
        stable_stringify(&props),
        "30".into(),
        "640x360".into(),
        "layout 640x360".into(),
        "10".into(),
        "frames 0+10".into(),
    ];
    let key = sha(&parts.iter().map(|s| s.as_bytes()).collect::<Vec<_>>());
    let file = proj.join("cache").join("scenes").join(format!("{key}.mov"));
    assert_eq!(out.out_file, file);

    let again = render_scene(req()).await.unwrap();
    assert!(again.cached);
    assert_eq!(again.out_file, file);
    assert!(prepare_scene(req()).await.unwrap().is_cached().await);
}

/// Two items of one scene both count as work before drawing; the second comes from the cache the first just filled,
/// and its share is reported done then, not left for the stage's end.
#[tokio::test(flavor = "multi_thread")]
async fn a_scene_found_in_the_cache_while_drawing_still_moves_the_bar() {
    prerequisites().await;
    let mut b = build(BuildOpts {
        clips: 1,
        ..Default::default()
    });
    add_scenes(&mut b, &[0, 60]);
    let out_file = b.root().join("out.mp4");
    let (r, mut rx) = req(&b, &out_file, 60.0);
    let events = tokio::spawn(async move {
        let mut v = vec![];
        while let Some(p) = rx.recv().await {
            v.push(p);
        }
        v
    });
    let r = {
        let _permit = RENDERS.acquire().await.unwrap();
        render_timeline(r).await.unwrap()
    };
    assert_eq!((r.scenes_drawn, r.scenes_cached), (1, 1));
    let scenes: Vec<Progress> = events
        .await
        .unwrap()
        .into_iter()
        .filter(|p| p.stage == RenderStage::Scenes)
        .collect();
    assert!(scenes.len() >= 3, "{scenes:?}");
    // The event before the stage's own end already has the scenes whole.
    assert_eq!(scenes[scenes.len() - 2].frac, 1.0, "{scenes:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn fails_early_with_a_preflight_error_listing_missing_assets() {
    let mut b = build(BuildOpts {
        clips: 1,
        ..Default::default()
    });
    b.state.project.assets.get_mut("v").unwrap().path = "media/gone.mp4".into();
    let err = render(&b, &b.root().join("o.mp4"), 60.0).await.unwrap_err();
    assert_eq!(err.code(), "Preflight");
    match err {
        RenderError::Preflight { errors, .. } => assert_eq!(
            errors,
            vec![PreflightError::MissingMedia {
                assets: vec!["v".into()]
            }]
        ),
        other => panic!("{other:?}"),
    }
}

// --- compose.int.test.ts ---------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn renders_a_3_s_timeline_bars_plus_captions_plus_tone_at_minus_6_db() {
    let enc = prerequisites().await;
    let tmp = TempDir::new();
    let (mut project, mut sequence) = create_project(
        "t",
        CreateProjectOpts {
            fps: Some(30.0),
            ..Default::default()
        },
    );
    let bars = fixtures()
        .join("bars-5s.mp4")
        .to_string_lossy()
        .into_owned();
    let tone = fixtures()
        .join("tone-3s.wav")
        .to_string_lossy()
        .into_owned();
    project
        .assets
        .insert("v".into(), asset("v", &bars, AssetKind::Video, 150));
    project
        .assets
        .insert("a".into(), asset("a", &tone, AssetKind::Audio, 90));
    let mut c1 = clip("c1", 0, "v", 90);
    if let Item::Clip(c) = &mut c1 {
        c.transform.scale = Keyed::Num(0.8);
        c.transform.rotation = Keyed::Num(5.0);
        c.transform.opacity = Keyed::Num(0.9);
    }
    sequence.tracks[0].items.push(c1);
    let mut m1 = clip("m1", 0, "a", 90);
    if let Item::Clip(c) = &mut m1 {
        c.volume_db = Keyed::Num(-6.0);
    }
    sequence.tracks[1].items.push(m1);
    for (id, start, text) in [
        ("k1", 0, "a:b 'c'"),
        ("k2", 45, "안녕하세요, 100% 한글; [테스트]"),
    ] {
        sequence.tracks[2].items.push(Item::Caption(CaptionItem {
            id: id.into(),
            start,
            version: 1,
            duration: 45,
            text: text.into(),
            style: "default".into(),
            look: None,
        }));
    }
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let range = Range { start: 0, end: 90 };
    let layers = resolve_timeline(&state, &seq_id, range, "").unwrap();
    let p = *preset("preview").unwrap();
    let g = build_graph(
        &layers,
        &GraphOptions {
            fps: 30.0,
            width: p.width as f64,
            height: p.height as f64,
            range,
            use_proxies: false,
            scene_files: Default::default(),
            project_width: Some(state.project.width as f64),
            project_height: Some(state.project.height as f64),
            sample_rate: None,
            font_file: None,
            only: None,
            alpha_files: Default::default(),
            speed_files: Default::default(),
            speed_sounds: Default::default(),
            effect_files: Default::default(),
            untagged_hd: Default::default(),
            ducking: Default::default(),
            lut_files: Default::default(),
            caption_files: Default::default(),
        },
    )
    .unwrap();
    let script = tmp.0.join("filter.txt");
    std::fs::write(&script, &g.filter).unwrap();
    let out = tmp.0.join("out.mp4");
    let mut args: Vec<OsString> = vec!["-y".into(), "-hide_banner".into()];
    args.extend(g.inputs.iter().flatten().map(OsString::from));
    args.extend(["-/filter_complex".into(), script.into_os_string()]);
    args.extend(
        ["-map", &g.video_out, "-map", &g.audio_out]
            .iter()
            .map(OsString::from),
    );
    args.extend(p.video_args(&enc).unwrap().into_iter().map(OsString::from));
    args.extend(p.audio_args.iter().map(OsString::from));
    args.push(out.clone().into_os_string());
    {
        let _permit = RENDERS.acquire().await.unwrap();
        ovs_media::run(
            &ovs_media::ffmpeg_path().unwrap(),
            &args,
            Default::default(),
        )
        .await
        .unwrap();
    }
    let pr = ovs_media::probe(&out).await.unwrap();
    assert!(
        pr.duration_sec > 2.95 && pr.duration_sec < 3.05,
        "{}",
        pr.duration_sec
    );
    assert!(pr.has_audio);
    assert_eq!((pr.width, pr.height), (Some(960), Some(540)));
}

// --- playbook.test.ts --------------------------------------------------------------------------------------

/// `<!-- example:NAME -->` followed by a fenced block: NAME -> code.
fn examples(md: &str) -> Vec<(String, String)> {
    let md = md.replace("\r\n", "\n");
    let mut out = vec![];
    let mut rest = md.as_str();
    while let Some(at) = rest.find("<!-- example:") {
        rest = &rest[at + "<!-- example:".len()..];
        let Some(end) = rest.find(" -->\n```") else {
            continue;
        };
        let name = rest[..end].to_string();
        let after = &rest[end + " -->\n```".len()..];
        let Some(nl) = after.find('\n') else { continue };
        let lang = &after[..nl];
        if lang.is_empty() || !lang.chars().all(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let body = &after[nl + 1..];
        let Some(close) = body.find("\n```") else {
            continue;
        };
        out.push((name, body[..close].to_string()));
    }
    out
}

/// The agent guide's topic files (playbooks/guide), where its code examples live.
fn skill_md() -> String {
    let mut files: Vec<_> = std::fs::read_dir(repo_root().join("playbooks/guide"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    files
        .iter()
        .map(|p| std::fs::read_to_string(p).unwrap())
        .collect::<Vec<_>>()
        .join(
            "
",
        )
}

#[test]
fn contains_both_examples() {
    let mut names: Vec<String> = examples(&skill_md()).into_iter().map(|e| e.0).collect();
    names.sort();
    assert_eq!(names, ["lower-third.html", "title-card.tsx"]);
}

async fn renders_example(name: &str) {
    let runtime = repo_root().join("packages/scene/dist/scene-runtime.js");
    assert!(
        runtime.is_file(),
        "scene runtime missing: run `pnpm --filter @ovs/scene build`"
    );
    ovs_media::ffmpeg_path().expect("ffmpeg not found: set OVS_FFMPEG");
    let src = examples(&skill_md())
        .into_iter()
        .find(|e| e.0 == name)
        .unwrap()
        .1;
    let tmp = TempDir::new();
    let proj = tmp.0.join("ovs-playbook");
    std::fs::create_dir_all(proj.join("scenes")).unwrap();
    std::fs::write(proj.join("scenes").join(name), src).unwrap();
    let r = render_scene(SceneRenderReq::new(
        &proj,
        format!("scenes/{name}"),
        30.0,
        640,
        360,
        10,
    ))
    .await
    .unwrap();
    assert!(r.out_file.is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn renders_title_card_tsx_10_frames() {
    renders_example("title-card.tsx").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn renders_lower_third_html_10_frames() {
    renders_example("lower-third.html").await;
}

// --- VFX spec: a mask applied in the real render ----------------------------------------------------------

pub(crate) async fn ffmpeg_make(args: &[&str], out: &Path) {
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

/// The RGB of one pixel of `file` at `t` seconds (x, y in 0..1 of the frame).
async fn pixel(file: &Path, t: f64, x: f64, y: f64) -> [u8; 3] {
    let out = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-ss", &t.to_string(), "-i"])
        .arg(file)
        .args([
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-vf",
            "scale=100:100",
            "-",
        ])
        .output()
        .unwrap();
    let (px, py) = ((x * 99.0) as usize, (y * 99.0) as usize);
    let i = (py * 100 + px) * 3;
    [out.stdout[i], out.stdout[i + 1], out.stdout[i + 2]]
}

/// Red (masked: left half kept, for source 0–1 s) over blue; 2 s rendered.
async fn render_masked(tmp: &TempDir, enc: &str) -> PathBuf {
    let (red, blue, mask) = (
        tmp.0.join("빨강 red.mp4"),
        tmp.0.join("blue.mp4"),
        tmp.0.join("mask 마스크.mkv"),
    );
    let enc_args = ["-c:v", "mpeg4", "-q:v", "2", "-pix_fmt", "yuv420p"];
    ffmpeg_make(
        &[
            &["-f", "lavfi", "-i", "color=c=red:s=320x180:r=30:d=2"][..],
            &enc_args,
        ]
        .concat(),
        &red,
    )
    .await;
    ffmpeg_make(
        &[
            &["-f", "lavfi", "-i", "color=c=blue:s=320x180:r=30:d=2"][..],
            &enc_args,
        ]
        .concat(),
        &blue,
    )
    .await;
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=white:s=160x180:r=30:d=1",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=160x180:r=30:d=1",
            "-filter_complex",
            "[0][1]hstack,format=gray",
            "-c:v",
            "ffv1",
        ],
        &mask,
    )
    .await;
    let (mut project, mut sequence) = create_project(
        "t",
        CreateProjectOpts {
            fps: Some(30.0),
            ..Default::default()
        },
    );
    let s = |p: &Path| p.to_string_lossy().into_owned();
    project
        .assets
        .insert("r".into(), asset("r", &s(&red), AssetKind::Video, 60));
    project
        .assets
        .insert("b".into(), asset("b", &s(&blue), AssetKind::Video, 60));
    let mut k = asset("k", &s(&mask), AssetKind::Video, 30);
    k.role = Some("mask".into());
    k.of = Some("r".into());
    k.mask_from_sec = Some(0.0);
    k.mask_to_sec = Some(1.0);
    project.assets.insert("k".into(), k);
    sequence.tracks[0].items.push(clip("blue", 0, "b", 60));
    let mut top = clip("red", 0, "r", 60);
    if let Item::Clip(c) = &mut top {
        c.mask = Some(ovs_project::Mask {
            asset: "k".into(),
            invert: false,
            feather: 0.0,
            grow: 0.0,
        });
    }
    sequence.tracks.insert(
        1,
        Track {
            id: "tv2".into(),
            kind: TrackKind::Video,
            name: "V2".into(),
            muted: false,
            locked: false,
            solo: false,
            ripple: true,
            height: None,
            color: None,
            group: None,
            volume_db: None,
            pan: None,
            duck: None,
            look: None,
            items: vec![top],
        },
    );
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let range = Range { start: 0, end: 60 };
    let layers = resolve_timeline(&state, &seq_id, range, "").unwrap();
    let p = *preset("preview").unwrap();
    let g = build_graph(
        &layers,
        &GraphOptions {
            fps: 30.0,
            width: p.width as f64,
            height: p.height as f64,
            range,
            use_proxies: false,
            scene_files: Default::default(),
            project_width: Some(state.project.width as f64),
            project_height: Some(state.project.height as f64),
            sample_rate: None,
            font_file: None,
            only: Some(ovs_render::compose::graph::Only::Video),
            alpha_files: Default::default(),
            speed_files: Default::default(),
            speed_sounds: Default::default(),
            effect_files: Default::default(),
            untagged_hd: Default::default(),
            ducking: Default::default(),
            lut_files: Default::default(),
            caption_files: Default::default(),
        },
    )
    .unwrap();
    let script = tmp.0.join("filter.txt");
    std::fs::write(&script, &g.filter).unwrap();
    let out = tmp.0.join("masked.mp4");
    let mut args: Vec<OsString> = vec!["-y".into(), "-hide_banner".into()];
    args.extend(g.inputs.iter().flatten().map(OsString::from));
    args.extend([
        "-/filter_complex".into(),
        script.into_os_string(),
        "-map".into(),
        g.video_out.clone().into(),
    ]);
    args.extend(p.video_args(enc).unwrap().into_iter().map(OsString::from));
    args.push(out.clone().into_os_string());
    let _permit = RENDERS.acquire().await.unwrap();
    ovs_media::run(
        &ovs_media::ffmpeg_path().unwrap(),
        &args,
        Default::default(),
    )
    .await
    .unwrap();
    out
}

fn near(c: [u8; 3], want: [u8; 3]) -> bool {
    c.iter()
        .zip(want)
        .all(|(a, b)| (*a as i32 - b as i32).abs() < 60)
}

#[tokio::test(flavor = "multi_thread")]
async fn masked_clip_renders_transparent_outside_mask() {
    let enc = prerequisites().await;
    let tmp = TempDir::new();
    let out = render_masked(&tmp, &enc).await;
    let (left, right) = (
        pixel(&out, 0.5, 0.25, 0.5).await,
        pixel(&out, 0.5, 0.75, 0.5).await,
    );
    assert!(near(left, [255, 0, 0]), "left {left:?}");
    assert!(near(right, [0, 0, 255]), "right {right:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn mask_outside_range_is_black() {
    let enc = prerequisites().await;
    let tmp = TempDir::new();
    let out = render_masked(&tmp, &enc).await;
    // Past the mask's 1 s nothing of the red clip is kept: blue shows everywhere.
    let left = pixel(&out, 1.5, 0.25, 0.5).await;
    assert!(near(left, [0, 0, 255]), "left {left:?}");
}

// --- Spec 2026-12-12: a blur item in the real render ---------------------------------------------------------

/// White left half, black right half (2 s), with a blur item of `kind` over the middle from 0.5 s to 1.5 s on a
/// track above; rendered at the preview size through the real graph.
async fn render_blurred(tmp: &TempDir, enc: &str, kind: ovs_project::BlurKind, x: f64) -> PathBuf {
    let src = tmp.0.join("반반 half.mp4");
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=white:s=160x180:r=30:d=2",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=160x180:r=30:d=2",
            "-filter_complex",
            "[0][1]hstack,format=yuv420p",
            "-c:v",
            "mpeg4",
            "-q:v",
            "2",
        ],
        &src,
    )
    .await;
    let (mut project, mut sequence) = create_project(
        "t",
        CreateProjectOpts {
            fps: Some(30.0),
            ..Default::default()
        },
    );
    project.assets.insert(
        "h".into(),
        asset("h", &src.to_string_lossy(), AssetKind::Video, 60),
    );
    sequence.tracks[0].items.push(clip("half", 0, "h", 60));
    sequence.tracks.insert(
        1,
        Track {
            id: "tb".into(),
            kind: TrackKind::Video,
            name: "Blur".into(),
            muted: false,
            locked: false,
            solo: false,
            ripple: true,
            height: None,
            color: None,
            group: None,
            volume_db: None,
            pan: None,
            duck: None,
            look: None,
            items: vec![Item::Blur(ovs_project::BlurItem {
                id: "b".into(),
                start: 15,
                version: 1,
                duration: 30,
                region: ovs_project::BlurRegion {
                    x,
                    y: 340.0,
                    w: 400.0,
                    h: 400.0,
                },
                kind,
                strength: 100.0,
            })],
        },
    );
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let range = Range { start: 0, end: 60 };
    let layers = resolve_timeline(&state, &seq_id, range, "").unwrap();
    let p = *preset("preview").unwrap();
    let g = build_graph(
        &layers,
        &GraphOptions {
            fps: 30.0,
            width: p.width as f64,
            height: p.height as f64,
            range,
            use_proxies: false,
            scene_files: Default::default(),
            project_width: Some(state.project.width as f64),
            project_height: Some(state.project.height as f64),
            sample_rate: None,
            font_file: None,
            only: Some(ovs_render::compose::graph::Only::Video),
            alpha_files: Default::default(),
            speed_files: Default::default(),
            speed_sounds: Default::default(),
            effect_files: Default::default(),
            untagged_hd: Default::default(),
            ducking: Default::default(),
            lut_files: Default::default(),
            caption_files: Default::default(),
        },
    )
    .unwrap();
    let script = tmp.0.join("filter.txt");
    std::fs::write(&script, &g.filter).unwrap();
    let out = tmp.0.join("blurred.mp4");
    let mut args: Vec<OsString> = vec!["-y".into(), "-hide_banner".into()];
    args.extend(g.inputs.iter().flatten().map(OsString::from));
    args.extend([
        "-/filter_complex".into(),
        script.into_os_string(),
        "-map".into(),
        g.video_out.clone().into(),
    ]);
    args.extend(p.video_args(enc).unwrap().into_iter().map(OsString::from));
    args.push(out.clone().into_os_string());
    let _permit = RENDERS.acquire().await.unwrap();
    ovs_media::run(
        &ovs_media::ffmpeg_path().unwrap(),
        &args,
        Default::default(),
    )
    .await
    .unwrap();
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blur_item_blurs_its_rectangle_for_its_time_only() {
    let enc = prerequisites().await;
    let tmp = TempDir::new();
    let out = render_blurred(&tmp, &enc, ovs_project::BlurKind::Blur, 760.0).await;
    // Just left of the edge, inside the rectangle: white before, smeared towards grey while the blur runs.
    let before = pixel(&out, 0.2, 0.47, 0.5).await;
    let during = pixel(&out, 1.0, 0.47, 0.5).await;
    let after = pixel(&out, 1.8, 0.47, 0.5).await;
    assert!(before[0] > 240, "before {before:?}");
    assert!(during[0] < 225 && during[0] > 100, "during {during:?}");
    assert!(after[0] > 240, "after {after:?}");
    // Outside the rectangle (above it) the edge stays sharp while it runs.
    let above = pixel(&out, 1.0, 0.47, 0.15).await;
    assert!(above[0] > 240, "above {above:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pixelate_item_turns_its_rectangle_into_blocks() {
    let enc = prerequisites().await;
    let tmp = TempDir::new();
    let out = render_blurred(&tmp, &enc, ovs_project::BlurKind::Pixelate, 730.0).await;
    // Blocks of 50 px (100 at the project size) from the crop's left edge at 364 px: the block 464..514 holds 16
    // white and 34 black columns, so while it runs a white pixel just left of the edge turns dark grey.
    let before = pixel_at(&out, 0.2, 475, 270).await;
    let during = pixel_at(&out, 1.0, 475, 270).await;
    assert!(before[0] > 240, "before {before:?}");
    assert!(during[0] > 30 && during[0] < 160, "during {during:?}");
    // The block 414..464 is all white and stays white.
    let white = pixel_at(&out, 1.0, 440, 270).await;
    assert!(white[0] > 240, "white {white:?}");
}

/// The RGB of the pixel at (x, y) of `file` at `t` seconds, at the file's own size.
async fn pixel_at(file: &Path, t: f64, x: u32, y: u32) -> [u8; 3] {
    let out = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-ss", &t.to_string(), "-i"])
        .arg(file)
        .args([
            "-frames:v",
            "1",
            "-vf",
            &format!("format=rgb24,crop=1:1:{x}:{y}"),
        ])
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"])
        .output()
        .unwrap();
    [out.stdout[0], out.stdout[1], out.stdout[2]]
}

// --- Keyframes and native looks (stage 1, Task 10): the full chain in the real render ---------------------------

/// A one-frame PNG made by ffmpeg from a lavfi graph.
async fn png(tmp: &TempDir, name: &str, graph: &str) -> String {
    let out = tmp.0.join(name);
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            graph,
            "-frames:v",
            "1",
            "-pix_fmt",
            "rgb24",
        ],
        &out,
    )
    .await;
    out.to_string_lossy().into_owned()
}

fn image_asset(id: &str, path: &str) -> Asset {
    asset(id, path, AssetKind::Image, 300)
}

fn image_clip(id: &str, start: i64, asset: &str, len: i64, f: impl FnOnce(&mut ClipItem)) -> Item {
    let Item::Clip(mut c) = clip(id, start, asset, len) else {
        unreachable!()
    };
    f(&mut c);
    Item::Clip(c)
}

fn video_track(id: &str, items: Vec<Item>) -> Track {
    Track {
        id: id.into(),
        kind: TrackKind::Video,
        name: id.into(),
        muted: false,
        locked: false,
        solo: false,
        ripple: true,
        height: None,
        color: None,
        group: None,
        volume_db: None,
        pan: None,
        duck: None,
        look: None,
        items,
    }
}

/// Renders the sequence's picture at the project size (320×180, at the project's rate) through the real graph, losslessly (FFV1),
/// so pixels read back are the graph's own.
async fn render_project_size(tmp: &TempDir, state: &State, seq_id: &str, frames: i64) -> PathBuf {
    let range = Range {
        start: 0,
        end: frames,
    };
    let layers = resolve_timeline(state, seq_id, range, "").unwrap();
    let g = build_graph(
        &layers,
        &GraphOptions {
            fps: state.project.fps,
            width: 320.0,
            height: 180.0,
            range,
            use_proxies: false,
            scene_files: Default::default(),
            project_width: Some(320.0),
            project_height: Some(180.0),
            sample_rate: None,
            font_file: None,
            only: Some(ovs_render::compose::graph::Only::Video),
            alpha_files: Default::default(),
            speed_files: Default::default(),
            speed_sounds: Default::default(),
            effect_files: Default::default(),
            untagged_hd: Default::default(),
            ducking: Default::default(),
            lut_files: Default::default(),
            caption_files: Default::default(),
        },
    )
    .unwrap();
    let script = tmp.0.join("filter.txt");
    std::fs::write(&script, &g.filter).unwrap();
    let _masks = ovs_render::compose::shapes::write_all(&g.masks).unwrap();
    let out = tmp.0.join("full chain 전체.mkv");
    let mut args: Vec<OsString> = vec!["-y".into(), "-hide_banner".into()];
    args.extend(g.inputs.iter().flatten().map(OsString::from));
    args.extend([
        "-/filter_complex".into(),
        script.into_os_string(),
        "-map".into(),
        g.video_out.clone().into(),
        "-c:v".into(),
        "ffv1".into(),
    ]);
    args.push(out.clone().into_os_string());
    let _permit = RENDERS.acquire().await.unwrap();
    let r = ovs_media::run(
        &ovs_media::ffmpeg_path().unwrap(),
        &args,
        Default::default(),
    )
    .await;
    assert!(r.is_ok(), "{r:?}\n{}", g.filter);
    out
}

fn project_320() -> (ovs_project::Project, ovs_project::Sequence) {
    create_project(
        "t",
        CreateProjectOpts {
            fps: Some(30.0),
            width: Some(320),
            height: Some(180),
        },
    )
}

fn close(c: [u8; 3], want: [u8; 3], tol: i32) -> bool {
    c.iter()
        .zip(want)
        .all(|(a, b)| (*a as i32 - b as i32).abs() <= tol)
}

/// Four stretches of ten frames, each a 64×64 picture fitted to 180×180 in the middle of a 320×180 frame (x 70..250):
/// a white square with its left half cropped; a left-red/right-blue square flipped; a mid grey one stop darker; a
/// mid grey screened over a grey base.
#[tokio::test(flavor = "multi_thread")]
async fn full_chain_static_pixels() {
    prerequisites().await;
    let tmp = TempDir::new();
    let white = png(&tmp, "white 흰색.png", "color=c=white:s=64x64").await;
    let split = png(
        &tmp,
        "split.png",
        "color=c=red:s=32x64[a];color=c=blue:s=32x64[b];[a][b]hstack",
    )
    .await;
    let grey = png(&tmp, "grey.png", "color=c=0x808080:s=64x64").await;
    let base = png(&tmp, "base.png", "color=c=0x808080:s=320x180").await;
    let (mut project, mut sequence) = project_320();
    for (id, p) in [("w", &white), ("s", &split), ("g", &grey), ("b", &base)] {
        project.assets.insert(id.into(), image_asset(id, p));
    }
    let n = |v: f64| Some(Keyed::Num(v));
    sequence.tracks[0].items.extend([
        image_clip("crop", 0, "w", 10, |c| c.transform.crop_left = n(0.5)),
        image_clip("flip", 10, "s", 10, |c| c.transform.flip_x = Some(true)),
        image_clip("dark", 20, "g", 10, |c| {
            c.color = Some(ovs_project::Color {
                exposure: n(-1.0),
                ..Default::default()
            })
        }),
        image_clip("base", 30, "b", 10, |_| {}),
    ]);
    sequence.tracks.insert(
        1,
        video_track(
            "tv2",
            vec![image_clip("screen", 30, "g", 10, |c| {
                c.transform.blend = Some(ovs_project::Blend::Screen)
            })],
        ),
    );
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let out = render_project_size(&tmp, &state, &seq_id, 40).await;
    let at = |k: i64| (k * 10 + 5) as f64 / 30.0;
    // Crop: the left half of the square is gone (black beneath), the right half stays white.
    let (l, r) = (
        pixel_at(&out, at(0), 115, 90).await,
        pixel_at(&out, at(0), 205, 90).await,
    );
    assert!(close(l, [0, 0, 0], 8), "cropped half {l:?}");
    assert!(close(r, [255, 255, 255], 8), "kept half {r:?}");
    // Flip: blue on the left, red on the right.
    let (l, r) = (
        pixel_at(&out, at(1), 115, 90).await,
        pixel_at(&out, at(1), 205, 90).await,
    );
    assert!(near(l, [0, 0, 255]) && l[2] > 200, "flipped left {l:?}");
    assert!(near(r, [255, 0, 0]) && r[0] > 200, "flipped right {r:?}");
    // Exposure −1: mid grey 128 to half of it.
    let d = pixel_at(&out, at(2), 160, 90).await;
    assert!(close(d, [64, 64, 64], 3), "one stop darker {d:?}");
    // Screen: grey over grey brightens (1 − (1 − ½)² = ¾ → ~191); outside the square the base stays grey.
    let (s, o) = (
        pixel_at(&out, at(3), 160, 90).await,
        pixel_at(&out, at(3), 30, 90).await,
    );
    assert!(close(s, [191, 191, 191], 6), "screened {s:?}");
    assert!(close(o, [128, 128, 128], 4), "base {o:?}");
}

/// A masked image clip (its right half masked out) with its top quarter cropped and a red flash at full strength over
/// a blue base: only the kept pixels turn red; the masked-out and cropped ones show the base.
#[tokio::test(flavor = "multi_thread")]
async fn wash_and_crop_keep_transparency() {
    prerequisites().await;
    let tmp = TempDir::new();
    let green = png(&tmp, "green.png", "color=c=0x00ff00:s=64x64").await;
    let mask = png(
        &tmp,
        "mask 마스크.png",
        "color=c=white:s=32x64[a];color=c=black:s=32x64[b];[a][b]hstack",
    )
    .await;
    let blue = png(&tmp, "blue.png", "color=c=blue:s=320x180").await;
    let (mut project, mut sequence) = project_320();
    project.assets.insert("g".into(), image_asset("g", &green));
    project.assets.insert("b".into(), image_asset("b", &blue));
    let mut k = image_asset("k", &mask);
    k.role = Some("mask".into());
    k.of = Some("g".into());
    k.mask_from_sec = Some(0.0);
    k.mask_to_sec = Some(10.0);
    project.assets.insert("k".into(), k);
    sequence.tracks[0]
        .items
        .push(image_clip("base", 0, "b", 30, |_| {}));
    let top = image_clip("top", 0, "g", 30, |c| {
        c.mask = Some(ovs_project::Mask {
            asset: "k".into(),
            invert: false,
            feather: 0.0,
            grow: 0.0,
        });
        c.transform.crop_top = Some(Keyed::Num(0.25));
        c.effects = Some(vec![ovs_project::ClipEffect::Preset(
            ovs_project::PresetEffect {
                id: "fl".into(),
                effect: ovs_project::PresetKind::Flash,
                on: true,
                settings: ovs_project::PresetSettings {
                    at: 0,
                    length: 30,
                    strength: 1.0,
                    speed: None,
                    seed: None,
                    color: Some("#ff0000".into()),
                },
                channels: ovs_project::Channels {
                    wash: Some(vec![ovs_project::Key {
                        f: 0,
                        v: 1.0,
                        ease: None,
                        ..Default::default()
                    }]),
                    ..Default::default()
                },
            },
        )]);
    });
    sequence.tracks.insert(1, video_track("tv2", vec![top]));
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let out = render_project_size(&tmp, &state, &seq_id, 30).await;
    let t = 0.5;
    let kept = pixel_at(&out, t, 115, 120).await;
    assert!(
        close(kept, [255, 0, 0], 12),
        "kept pixels take the wash {kept:?}"
    );
    let masked = pixel_at(&out, t, 205, 120).await;
    assert!(
        close(masked, [0, 0, 255], 12),
        "masked-out pixels show the base {masked:?}"
    );
    let cropped = pixel_at(&out, t, 115, 20).await;
    assert!(
        close(cropped, [0, 0, 255], 12),
        "cropped pixels show the base {cropped:?}"
    );
    let outside = pixel_at(&out, t, 30, 90).await;
    assert!(
        close(outside, [0, 0, 255], 12),
        "outside the picture {outside:?}"
    );
}

/// Crops at part-pixel sizes on a white picture the size of the frame (drawn 1:1 over black): a right crop of 32.99
/// px and a bottom crop of 18.56 px take the last column and row too, and a left crop of a third of a pixel takes
/// column 0 and nothing else (a box `iw*f` wide truncated to 0 used to blank the whole picture).
#[tokio::test(flavor = "multi_thread")]
async fn part_pixel_crops_reach_the_edge_and_a_tiny_one_keeps_the_picture() {
    prerequisites().await;
    let tmp = TempDir::new();
    let white = png(&tmp, "white.png", "color=c=white:s=320x180").await;
    let (mut project, mut sequence) = project_320();
    project.assets.insert("w".into(), image_asset("w", &white));
    let n = |v: f64| Some(Keyed::Num(v));
    sequence.tracks[0]
        .items
        .push(image_clip("crop", 0, "w", 10, |c| {
            c.transform.crop_right = n(32.99 / 320.0);
            c.transform.crop_bottom = n(18.56 / 180.0);
            c.transform.crop_left = n(0.32 / 320.0);
        }));
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let out = render_project_size(&tmp, &state, &seq_id, 10).await;
    let t = 5.0 / 30.0;
    let (black, white) = ([0, 0, 0], [255, 255, 255]);
    for (x, y, want, what) in [
        (319, 90, black, "last column (right crop)"),
        (287, 90, black, "first cropped column on the right"),
        (286, 90, white, "last kept column on the right"),
        (160, 179, black, "last row (bottom crop)"),
        (160, 161, black, "first cropped row at the bottom"),
        (160, 160, white, "last kept row at the bottom"),
        (0, 90, black, "column 0 (a third of a pixel cropped)"),
        (1, 90, white, "column 1"),
        (160, 90, white, "the middle"),
    ] {
        let c = pixel_at(&out, t, x, y).await;
        assert!(close(c, want, 8), "{what} ({x}, {y}): {c:?}");
    }
}

// --- Keyframes and native looks (stage 1, Task 11): keyed values through sendcmd in the real render ---------------

/// A 320×180 picture, transparent but for a white 32×32 square in its middle (x 144..175, y 74..105).
async fn square_png(tmp: &TempDir) -> String {
    let out = tmp.0.join("square 네모.png");
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=black@0:s=320x180,format=rgba,drawbox=x=144:y=74:w=32:h=32:color=white:t=fill:replace=1",
            "-frames:v",
            "1",
            "-pix_fmt",
            "rgba",
        ],
        &out,
    )
    .await;
    out.to_string_lossy().into_owned()
}

/// The grey levels of frame `n` (30 fps) of a 320×180 `file`.
async fn grey_frame(file: &Path, n: i64) -> Vec<u8> {
    // A seek lands on the first frame at or after its time: a little before frame n's time is frame n.
    let t = ((n as f64 - 0.3) / 30.0).max(0.0);
    let out = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-ss", &t.to_string(), "-i"])
        .arg(file)
        .args(["-frames:v", "1", "-f", "rawvideo", "-pix_fmt", "gray", "-"])
        .output()
        .unwrap();
    assert_eq!(out.stdout.len(), 320 * 180, "frame {n}");
    out.stdout
}

fn linear(a: f64, b: f64, last: i64) -> Keyed {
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

/// The square's x moves −100 → +100 over 30 frames: its centre column follows frame by frame.
#[tokio::test(flavor = "multi_thread")]
async fn keyed_position_moves_the_picture() {
    prerequisites().await;
    let tmp = TempDir::new();
    let sq = square_png(&tmp).await;
    let (mut project, mut sequence) = project_320();
    project.assets.insert("q".into(), image_asset("q", &sq));
    sequence.tracks[0]
        .items
        .push(image_clip("move", 0, "q", 30, |c| {
            c.transform.x = linear(-100.0, 100.0, 29)
        }));
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let out = render_project_size(&tmp, &state, &seq_id, 30).await;
    for n in [0, 15, 29] {
        let g = grey_frame(&out, n).await;
        let row = &g[90 * 320..91 * 320];
        let white: Vec<usize> = (0..320).filter(|&x| row[x] > 128).collect();
        assert!(!white.is_empty(), "frame {n}: no square");
        let centre = (white[0] + white[white.len() - 1]) as f64 / 2.0;
        let want = 159.5 + (-100.0 + 200.0 * n as f64 / 29.0);
        assert!(
            (centre - want).abs() <= 2.0,
            "frame {n}: centre {centre}, want {want}"
        );
    }
}

/// Scale 1 → 2 and rotation 0 → 90 in one chunk: the render runs and the square ends four times its first area.
#[tokio::test(flavor = "multi_thread")]
async fn keyed_scale_and_rotation_render() {
    prerequisites().await;
    let tmp = TempDir::new();
    let sq = square_png(&tmp).await;
    let (mut project, mut sequence) = project_320();
    project.assets.insert("q".into(), image_asset("q", &sq));
    sequence.tracks[0]
        .items
        .push(image_clip("grow", 0, "q", 30, |c| {
            c.transform.scale = linear(1.0, 2.0, 29);
            c.transform.rotation = linear(0.0, 90.0, 29);
        }));
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let out = render_project_size(&tmp, &state, &seq_id, 30).await;
    let area = |g: &[u8]| g.iter().filter(|&&p| p > 128).count() as f64;
    let first = area(&grey_frame(&out, 0).await);
    let last = area(&grey_frame(&out, 29).await);
    assert!(first > 0.0);
    let ratio = last / first;
    assert!(
        (3.6..=4.4).contains(&ratio),
        "areas {first} → {last}: {ratio}"
    );
}

/// Keys that jump at the clip's frame 10 (`hold` before): crop, exposure, a flash, saturation and temperature each
/// change the picture from that frame on, so each command reaches its filter. Five 20-frame clips in a row.
#[tokio::test(flavor = "multi_thread")]
async fn keyed_crop_colour_and_flash_change_in_the_chunk() {
    prerequisites().await;
    let tmp = TempDir::new();
    let white = png(&tmp, "white.png", "color=c=white:s=64x64").await;
    let grey = png(&tmp, "grey.png", "color=c=0x808080:s=64x64").await;
    let red = png(&tmp, "red.png", "color=c=0xc04040:s=64x64").await;
    let (mut project, mut sequence) = project_320();
    for (id, p) in [("w", &white), ("g", &grey), ("r", &red)] {
        project.assets.insert(id.into(), image_asset(id, p));
    }
    let jump = |to: f64| {
        Some(Keyed::Keys {
            keys: vec![
                ovs_project::Key {
                    f: 0,
                    v: 0.0,
                    ease: Some(ovs_project::Ease::Hold),
                    ..Default::default()
                },
                ovs_project::Key {
                    f: 10,
                    v: to,
                    ease: None,
                    ..Default::default()
                },
            ],
        })
    };
    let color = |f: &dyn Fn(&mut ovs_project::Color)| {
        let mut c = ovs_project::Color::default();
        f(&mut c);
        Some(c)
    };
    sequence.tracks[0].items.extend([
        image_clip("crop", 0, "w", 20, |c| c.transform.crop_left = jump(0.5)),
        image_clip("dark", 20, "g", 20, |c| {
            c.color = color(&|c| c.exposure = jump(-1.0))
        }),
        image_clip("flash", 40, "g", 20, |c| {
            c.effects = Some(vec![ovs_project::ClipEffect::Preset(
                ovs_project::PresetEffect {
                    id: "fl".into(),
                    effect: ovs_project::PresetKind::Flash,
                    on: true,
                    settings: ovs_project::PresetSettings {
                        at: 0,
                        length: 20,
                        strength: 1.0,
                        speed: None,
                        seed: None,
                        color: Some("#ff0000".into()),
                    },
                    channels: ovs_project::Channels {
                        wash: Some(vec![
                            ovs_project::Key {
                                f: 0,
                                v: 0.0,
                                ease: Some(ovs_project::Ease::Hold),
                                ..Default::default()
                            },
                            ovs_project::Key {
                                f: 10,
                                v: 1.0,
                                ease: None,
                                ..Default::default()
                            },
                        ]),
                        ..Default::default()
                    },
                },
            )])
        }),
        image_clip("grey out", 60, "r", 20, |c| {
            c.color = color(&|c| c.saturation = jump(-1.0))
        }),
        image_clip("warm", 80, "g", 20, |c| {
            c.color = color(&|c| c.temperature = jump(1.0))
        }),
    ]);
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let out = render_project_size(&tmp, &state, &seq_id, 100).await;
    let at = |clip: i64, f: i64| (clip * 20 + f) as f64 / 30.0;
    // Crop: the left half of the square goes at frame 10.
    let before = pixel_at(&out, at(0, 5), 115, 90).await;
    let after = pixel_at(&out, at(0, 15), 115, 90).await;
    assert!(
        close(before, [255, 255, 255], 8),
        "before the crop {before:?}"
    );
    assert!(close(after, [0, 0, 0], 8), "after the crop {after:?}");
    // Exposure −1 halves mid grey.
    let before = pixel_at(&out, at(1, 5), 160, 90).await;
    let after = pixel_at(&out, at(1, 15), 160, 90).await;
    assert!(
        close(before, [128, 128, 128], 3),
        "before exposure {before:?}"
    );
    assert!(close(after, [64, 64, 64], 3), "after exposure {after:?}");
    // The flash turns the picture red.
    let before = pixel_at(&out, at(2, 5), 160, 90).await;
    let after = pixel_at(&out, at(2, 15), 160, 90).await;
    assert!(
        close(before, [128, 128, 128], 3),
        "before the flash {before:?}"
    );
    assert!(close(after, [255, 0, 0], 12), "after the flash {after:?}");
    // Saturation −1 takes all the colour out: grey.
    let before = pixel_at(&out, at(3, 5), 160, 90).await;
    let after = pixel_at(&out, at(3, 15), 160, 90).await;
    let spread = |c: [u8; 3]| c[0] as i32 - c[2] as i32;
    assert!(spread(before) > 120, "before grey-out {before:?}");
    assert!(
        spread(after).abs() <= 4 && (after[0] as i32 - after[1] as i32).abs() <= 4,
        "after grey-out {after:?}"
    );
    // Warm: red rises over blue.
    let before = pixel_at(&out, at(4, 5), 160, 90).await;
    let after = pixel_at(&out, at(4, 15), 160, 90).await;
    assert!(
        close(before, [128, 128, 128], 3),
        "before warming {before:?}"
    );
    assert!(
        after[0] as i32 - after[2] as i32 > 20,
        "after warming {after:?}"
    );
}

/// The grey levels of every frame of a 320×180 `file`.
async fn grey_frames(file: &Path) -> Vec<Vec<u8>> {
    let out = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(file)
        .args(["-f", "rawvideo", "-pix_fmt", "gray", "-"])
        .output()
        .unwrap();
    out.stdout.chunks(320 * 180).map(<[u8]>::to_vec).collect()
}

/// The first column of row 90 brighter than 200, per frame.
fn left_edges(frames: &[Vec<u8>]) -> Vec<Option<usize>> {
    frames
        .iter()
        .map(|f| (0..320).find(|&x| f[90 * 320 + x] > 200))
        .collect()
}

/// A 4K picture that is slow to decode (noise): white with a noisy bottom strip, or dark noise all over.
async fn slow_png(tmp: &TempDir, name: &str, mask: bool) -> String {
    let g = if mask {
        "color=c=white:s=3840x2160,format=rgb24,noise=alls=100:allf=u,drawbox=x=0:y=0:w=iw:h=ih*0.6:color=white:t=fill"
    } else {
        "color=c=0x202020:s=3840x2160,format=rgb24,noise=alls=40:allf=u"
    };
    png(tmp, name, g).await
}

/// A square whose x moves 4 px a frame over a lower clip that is slow to draw: on every frame its left edge is where
/// the keys put it (an overlay waiting on the slow picture took later frames' commands early).
#[tokio::test(flavor = "multi_thread")]
async fn keyed_position_over_a_lower_clip_is_frame_exact() {
    prerequisites().await;
    let tmp = TempDir::new();
    let sq = square_png(&tmp).await;
    let slow = slow_png(&tmp, "slow 느림.png", false).await;
    let (mut project, mut sequence) = project_320();
    project.assets.insert("q".into(), image_asset("q", &sq));
    project.assets.insert("s".into(), image_asset("s", &slow));
    sequence.tracks[0]
        .items
        .push(image_clip("under", 0, "s", 30, |_| {}));
    let top = image_clip("move", 0, "q", 30, |c| {
        c.transform.x = linear(0.0, 116.0, 29)
    });
    sequence.tracks.insert(1, video_track("tv2", vec![top]));
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let out = render_project_size(&tmp, &state, &seq_id, 30).await;
    let edges = left_edges(&grey_frames(&out).await);
    let want: Vec<Option<usize>> = (0..30).map(|n| Some(144 + 4 * n)).collect();
    assert_eq!(edges, want);
}

/// A masked square (a mask slow to decode) whose left crop and x both move each frame: crop commands reach the box
/// after alphamerge and the overlay on the frame they belong to. The left edge moves 1 px (crop) + 2 px (x) a frame.
#[tokio::test(flavor = "multi_thread")]
async fn a_masked_keyed_clip_is_frame_exact() {
    prerequisites().await;
    let tmp = TempDir::new();
    let sq = square_png(&tmp).await;
    let mask = slow_png(&tmp, "mask 마스크.png", true).await;
    let (mut project, mut sequence) = project_320();
    project.assets.insert("q".into(), image_asset("q", &sq));
    let mut k = image_asset("k", &mask);
    k.role = Some("mask".into());
    k.of = Some("q".into());
    k.mask_from_sec = Some(0.0);
    k.mask_to_sec = Some(10.0);
    project.assets.insert("k".into(), k);
    sequence.tracks[0]
        .items
        .push(image_clip("masked", 0, "q", 30, |c| {
            c.mask = Some(ovs_project::Mask {
                asset: "k".into(),
                invert: false,
                feather: 0.0,
                grow: 0.0,
            });
            // The crop's box ends just before column 144 + n of the picture; x moves 2 px a frame.
            c.transform.crop_left = Some(linear(144.0 / 320.0, 173.0 / 320.0, 29));
            c.transform.x = linear(0.0, 58.0, 29);
        }));
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let out = render_project_size(&tmp, &state, &seq_id, 30).await;
    let edges = left_edges(&grey_frames(&out).await);
    let want: Vec<Option<usize>> = (0..30).map(|n| Some(144 + 3 * n)).collect();
    assert_eq!(edges, want);
}

// --- Keyframes and native looks (stage 1, Task 12): keyed volume in the real render ------------------------------

/// A `seconds`-long stereo sine at `hz`, 48 kHz.
async fn tone(tmp: &TempDir, name: &str, hz: u32, seconds: u32) -> String {
    let out = tmp.0.join(name);
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            &format!("sine=frequency={hz}:sample_rate=48000:duration={seconds}"),
            "-ac",
            "2",
            "-c:a",
            "pcm_f32le",
        ],
        &out,
    )
    .await;
    out.to_string_lossy().into_owned()
}

pub(crate) fn audio_track(id: &str, items: Vec<Item>) -> Track {
    Track {
        id: id.into(),
        kind: TrackKind::Audio,
        name: id.into(),
        muted: false,
        locked: false,
        solo: false,
        ripple: true,
        height: None,
        color: None,
        group: None,
        volume_db: None,
        pan: None,
        duck: None,
        look: None,
        items,
    }
}

/// A clip of an audio asset whose volume goes from `a` to `b` dB over its source frames `from`..`to`.
fn faded_clip(
    id: &str,
    start: i64,
    asset: &str,
    len: i64,
    (from, a): (i64, f64),
    (to, b): (i64, f64),
) -> Item {
    let Item::Clip(mut c) = clip(id, start, asset, len) else {
        unreachable!()
    };
    c.volume_db = Keyed::Keys {
        keys: vec![
            ovs_project::Key {
                f: from,
                v: a,
                ease: None,
                ..Default::default()
            },
            ovs_project::Key {
                f: to,
                v: b,
                ease: None,
                ..Default::default()
            },
        ],
    };
    Item::Clip(c)
}

/// Renders the sequence's sound over `frames` (30 fps) through the real graph as 48 kHz floats; the left channel.
async fn render_sound(tmp: &TempDir, state: &State, seq_id: &str, frames: i64) -> Vec<f32> {
    let range = Range {
        start: 0,
        end: frames,
    };
    let layers = resolve_timeline(state, seq_id, range, "").unwrap();
    let g = build_graph(
        &layers,
        &GraphOptions {
            fps: 30.0,
            width: 320.0,
            height: 180.0,
            range,
            use_proxies: false,
            scene_files: Default::default(),
            project_width: Some(320.0),
            project_height: Some(180.0),
            sample_rate: Some(48000.0),
            font_file: None,
            only: Some(ovs_render::compose::graph::Only::Audio),
            alpha_files: Default::default(),
            speed_files: Default::default(),
            speed_sounds: Default::default(),
            effect_files: Default::default(),
            untagged_hd: Default::default(),
            ducking: Default::default(),
            lut_files: Default::default(),
            caption_files: Default::default(),
        },
    )
    .unwrap();
    let script = tmp.0.join("filter.txt");
    std::fs::write(&script, &g.filter).unwrap();
    let out = tmp.0.join("소리 sound.f32");
    let mut args: Vec<OsString> = vec!["-y".into(), "-hide_banner".into()];
    args.extend(g.inputs.iter().flatten().map(OsString::from));
    args.extend([
        "-/filter_complex".into(),
        script.into_os_string(),
        "-map".into(),
        g.audio_out.clone().into(),
        "-c:a".into(),
        "pcm_f32le".into(),
        "-f".into(),
        "f32le".into(),
    ]);
    args.push(out.clone().into_os_string());
    let _permit = RENDERS.acquire().await.unwrap();
    let r = ovs_media::run(
        &ovs_media::ffmpeg_path().unwrap(),
        &args,
        Default::default(),
    )
    .await;
    assert!(r.is_ok(), "{r:?}\n{}", g.filter);
    let bytes = std::fs::read(&out).unwrap();
    bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|s| f32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .collect()
}

/// 10 ms of samples (480 at 48 kHz) from `t` seconds.
fn window(s: &[f32], t: f64) -> &[f32] {
    let a = (t * 48000.0).round() as usize;
    &s[a..a + 480]
}

fn db(x: f64) -> f64 {
    20.0 * x.log10()
}

fn rms(w: &[f32]) -> f64 {
    (w.iter().map(|&x| x as f64 * x as f64).sum::<f64>() / w.len() as f64).sqrt()
}

/// The amplitude of the `hz` sine in a window (a whole number of its cycles, so other such sines add nothing).
pub(crate) fn amplitude(w: &[f32], hz: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (n, &x) in w.iter().enumerate() {
        let p = 2.0 * std::f64::consts::PI * hz * n as f64 / 48000.0;
        re += x as f64 * p.cos();
        im -= x as f64 * p.sin();
    }
    2.0 * (re * re + im * im).sqrt() / w.len() as f64
}

/// A 1 kHz tone faded −30 → 0 dB over 1 s: the level of each 10 ms window rises, never by more than 1.5 dB.
#[tokio::test(flavor = "multi_thread")]
async fn a_volume_fade_is_smooth() {
    prerequisites().await;
    let tmp = TempDir::new();
    let t = tone(&tmp, "tone 1k.wav", 1000, 3).await;
    let (mut project, mut sequence) = project_320();
    project
        .assets
        .insert("t".into(), asset("t", &t, AssetKind::Audio, 90));
    sequence.tracks.push(audio_track(
        "a1",
        vec![faded_clip("fade", 0, "t", 60, (0, -30.0), (30, 0.0))],
    ));
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let s = render_sound(&tmp, &state, &seq_id, 60).await;
    let full = db(rms(window(&s, 1.5)));
    let levels: Vec<f64> = (0..100)
        .map(|i| db(rms(window(&s, i as f64 / 100.0))) - full)
        .collect();
    assert!((levels[0] + 30.0).abs() < 0.5, "starts at {} dB", levels[0]);
    assert!(levels[99].abs() < 0.5, "ends at {} dB", levels[99]);
    for i in 1..levels.len() {
        let step = levels[i] - levels[i - 1];
        assert!(
            (0.0..=1.5).contains(&step),
            "window {i}: {} → {} dB",
            levels[i - 1],
            levels[i]
        );
    }
}

/// Two faded tones mixed: each one's gain at exact 10 ms windows is the gain Rust worked out for that block, so the
/// commands land on their own samples although the two branches meet in the mix.
#[tokio::test(flavor = "multi_thread")]
async fn volume_fades_in_a_mix_land_on_their_samples() {
    prerequisites().await;
    let tmp = TempDir::new();
    let (a, b) = (
        tone(&tmp, "a 1k.wav", 1000, 3).await,
        tone(&tmp, "b 2k.wav", 2000, 3).await,
    );
    let (mut project, mut sequence) = project_320();
    project
        .assets
        .insert("a".into(), asset("a", &a, AssetKind::Audio, 90));
    project
        .assets
        .insert("b".into(), asset("b", &b, AssetKind::Audio, 90));
    // A fades in over 0..1 s; B, from 0.5 s, fades out over its first second (0.5..1.5 s of the timeline).
    sequence.tracks.push(audio_track(
        "a1",
        vec![faded_clip("in", 0, "a", 60, (0, -30.0), (30, 0.0))],
    ));
    sequence.tracks.push(audio_track(
        "a2",
        vec![faded_clip("out", 15, "b", 45, (0, 0.0), (30, -30.0))],
    ));
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let s = render_sound(&tmp, &state, &seq_id, 60).await;
    let ref_a = amplitude(window(&s, 1.6), 1000.0);
    let ref_b = amplitude(window(&s, 0.5), 2000.0);
    for (t, want) in [
        (0.0, -30.0),
        (0.25, -22.5),
        (0.5, -15.0),
        (0.75, -7.5),
        (0.99, -0.3),
    ] {
        let got = db(amplitude(window(&s, t), 1000.0) / ref_a);
        assert!(
            (got - want).abs() < 0.05,
            "1 kHz at {t} s: {got} dB, want {want}"
        );
    }
    for (t, want) in [
        (0.51, -0.3),
        (0.75, -7.5),
        (1.0, -15.0),
        (1.25, -22.5),
        (1.6, -30.0),
    ] {
        let got = db(amplitude(window(&s, t), 2000.0) / ref_b);
        assert!(
            (got - want).abs() < 0.05,
            "2 kHz at {t} s: {got} dB, want {want}"
        );
    }
}

// --- Clip speed (stage 2, Task 9): every rendered frame is the frame the time map shows --------------------------

/// A 320×180 video of `frames` (at most 64) frames at 30 fps whose frame N is N in binary: six bands from the top,
/// band b light when bit b of N is set and dark grey (never black) when not. Bands survive the lossy encoders a render
/// goes through (grey levels a few steps apart did not).
async fn coded_source(tmp: &TempDir, name: &str, frames: i64) -> String {
    coded_source_at(tmp, name, frames, "30").await
}

/// [`coded_source`] at `rate` frames a second (an ffmpeg rate: `24`, `30000/1001`); past 64 frames the code repeats
/// (frame N shows N mod 64).
async fn coded_source_at(tmp: &TempDir, name: &str, frames: i64, rate: &str) -> String {
    let out = tmp.0.join(name);
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            &format!(
                "color=black:s=320x180:r={rate},format=gray,geq=lum='if(bitand(N,pow(2,floor(Y/30))),235,40)'"
            ),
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

/// A mask of `frames` frames: frame N white on its left half when `N + first` is even, on its right half when odd.
async fn parity_mask(tmp: &TempDir, name: &str, frames: i64, first: i64) -> String {
    let out = tmp.0.join(name);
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

/// A clip of source frames `in..out` from `start`, at `speed` (its length and shown range worked out as an edit does).
pub(crate) fn speed_clip(
    id: &str,
    start: i64,
    asset: &str,
    range: (i64, i64),
    speed: Keyed,
) -> ClipItem {
    let Item::Clip(mut c) = clip(id, start, asset, range.1) else {
        unreachable!()
    };
    c.r#in = range.0;
    c.try_with_speed(speed, None).unwrap()
}

fn ramp(a: f64, b: f64, last: i64) -> Keyed {
    linear(a, b, last)
}

/// A project (320×180, 30 fps) with the coded source `src` and `clips` on V2, over the slow noise picture on V1 when
/// `under`. The V2 clips play one after another.
async fn speed_project(
    tmp: &TempDir,
    clips: Vec<ClipItem>,
    under: bool,
    mask: Option<Asset>,
) -> Built {
    let project_dir = tmp.0.join("속도 project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let src = coded_source(tmp, "원본 coded.mkv", 64).await;
    let (mut project, mut sequence) = project_320();
    project
        .assets
        .insert("src".into(), asset("src", &src, AssetKind::Video, 64));
    let total: i64 = clips.iter().map(|c| c.start + c.len()).max().unwrap();
    if under {
        let slow = slow_png(tmp, "slow 느림.png", false).await;
        project.assets.insert("s".into(), image_asset("s", &slow));
        sequence.tracks[0]
            .items
            .push(image_clip("under", 0, "s", total, |_| {}));
    }
    if let Some(m) = mask {
        project.assets.insert(m.id.clone(), m);
    }
    let items = clips.into_iter().map(Item::Clip).collect();
    sequence.tracks.insert(1, video_track("tv2", items));
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    Built {
        // The caller's temp folder holds everything; this one is never made.
        tmp: TempDir(tmp.0.join("unused")),
        project_dir,
        state,
        seq_id,
    }
}

/// Renders `b` with `render_timeline` (preview preset) and reads every frame back at 320×180 in grey.
async fn render_speed(b: &Built, chunk_sec: f64) -> Vec<Vec<u8>> {
    let out = b.project_dir.join("결과 out.mp4");
    render(b, &out, chunk_sec).await.unwrap();
    let r = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(&out)
        .args([
            "-vf",
            "scale=320:180",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "gray",
            "-",
        ])
        .output()
        .unwrap();
    r.stdout.chunks(320 * 180).map(<[u8]>::to_vec).collect()
}

/// The mean grey level of `x0..x1` × `y0..y1` of a 320×180 frame.
fn mean(f: &[u8], (x0, x1): (usize, usize), (y0, y1): (usize, usize)) -> f64 {
    let mut s = 0.0;
    for y in y0..y1 {
        for x in x0..x1 {
            s += f[y * 320 + x] as f64;
        }
    }
    s / ((x1 - x0) * (y1 - y0)) as f64
}

/// The coded source frame shown in `x0..x1` × `y0..y1` of a 320×180 frame (the clip's six bands fill `y0..y1`), or
/// `None` where nothing of it shows (black).
fn coded(f: &[u8], x: (usize, usize), (y0, y1): (usize, usize)) -> Option<i64> {
    let band = (y1 - y0) / 6;
    let means: Vec<f64> = (0..6)
        .map(|b| {
            let top = y0 + b * band;
            mean(f, x, (top + band / 4, top + band - band / 4))
        })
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

/// Every timeline frame's source frame, by the time map, for clips on one track.
fn want_frames(clips: &[ClipItem]) -> Vec<i64> {
    let mut want = vec![];
    for c in clips {
        assert_eq!(c.start, want.len() as i64, "clips follow one another");
        want.extend((0..c.len()).map(|t| c.shown_frame_at(t)));
    }
    want
}

/// The source frames of the middle of the picture, where a clip at half size sits.
fn middle_frames(frames: &[Vec<u8>]) -> Vec<i64> {
    frames
        .iter()
        .map(|f| coded(f, (120, 200), (45, 135)).unwrap_or(-1))
        .collect()
}

fn half(mut c: ClipItem) -> ClipItem {
    c.transform.scale = Keyed::Num(0.5);
    c
}

/// Every frame of clips at 0.5x, 2x, 3x, 0.1x, -1x and -0.5x, over a lower picture that is slow to draw, is the
/// source frame the time map shows (reversed ones read their reversed intermediate; 2x, 3x and -1x end on the
/// source's last frame).
#[tokio::test(flavor = "multi_thread")]
async fn speed_frames_match_the_time_map() {
    prerequisites().await;
    let tmp = TempDir::new();
    let cases: [(f64, (i64, i64)); 6] = [
        (0.5, (5, 45)),
        (2.0, (0, 64)),
        (3.0, (0, 64)),
        (0.1, (20, 26)),
        (-1.0, (0, 64)),
        (-0.5, (10, 40)),
    ];
    let mut clips = vec![];
    let mut start = 0;
    for (k, (s, range)) in cases.into_iter().enumerate() {
        let c = half(speed_clip(
            &format!("s{k}"),
            start,
            "src",
            range,
            Keyed::Num(s),
        ));
        start += c.len();
        clips.push(c);
    }
    let want = want_frames(&clips);
    let b = speed_project(&tmp, clips, true, None).await;
    let got = middle_frames(&render_speed(&b, 60.0).await);
    assert_eq!(got.len(), want.len());
    let bad: Vec<(usize, i64, i64)> = (0..want.len())
        .filter(|&t| got[t] != want[t])
        .map(|t| (t, want[t], got[t]))
        .collect();
    assert!(bad.is_empty(), "(frame, want, got): {bad:?}");
}

/// A ramp from 1x to 0.25x (and the same backwards) in one-second chunks: the source frames across every chunk
/// boundary are the ones the map shows, as in one chunk.
#[tokio::test(flavor = "multi_thread")]
async fn ramp_across_chunks_matches_the_time_map() {
    prerequisites().await;
    let tmp = TempDir::new();
    let fwd = half(speed_clip("up", 0, "src", (0, 60), ramp(1.0, 0.25, 40)));
    let back = half(speed_clip(
        "down",
        fwd.len(),
        "src",
        (0, 60),
        ramp(-1.0, -0.25, 40),
    ));
    assert!(fwd.len() > 60 && back.len() > 60, "{}", fwd.len());
    let clips = vec![fwd, back];
    let want = want_frames(&clips);
    let b = speed_project(&tmp, clips, true, None).await;
    let got = middle_frames(&render_speed(&b, 1.0).await);
    assert_eq!(got, want);
}

/// Sources whose rate is not the project's (24 fps and 29.97 fps in a 30 fps project, at 1x, at 0.5x and reversed)
/// rendered in 12-frame chunks, whose boundaries fall between source frames, show on every frame the source frame
/// a render in one chunk shows: the frame grid is laid from the clip's in point, not from each decode's first frame.
/// The reversed clip is the 1x clip backwards (its intermediate is made in one-second pieces, laid on the same grid).
#[tokio::test(flavor = "multi_thread")]
async fn other_rate_sources_show_the_same_frames_in_chunks() {
    prerequisites().await;
    let tmp = TempDir::new();
    let s24 = coded_source_at(&tmp, "원본 24 fps.mov", 64, "24").await;
    let s2997 = coded_source_at(&tmp, "원본 29.97 fps.mkv", 600, "30000/1001").await;
    let (mut project, mut sequence) = project_320();
    let mut a24 = asset("s24", &s24, AssetKind::Video, 80);
    a24.src_fps = Some(24.0);
    let mut a2997 = asset("s2997", &s2997, AssetKind::Video, 600);
    a2997.src_fps = Some(29.97);
    project.assets.insert("s24".into(), a24);
    project.assets.insert("s2997".into(), a2997);
    // 72 frames of the 24 fps source; 48 of the 29.97 fps one from frame 480, where its frames drift past half a
    // project frame (at 500); the same 48 frames backwards; 24 fps frames 0..30 at half speed.
    let Item::Clip(a) = clip("a", 0, "s24", 72) else {
        unreachable!()
    };
    let Item::Clip(mut b) = clip("b", 72, "s2997", 528) else {
        unreachable!()
    };
    b.r#in = 480;
    let r = speed_clip("r", 120, "s2997", (480, 528), Keyed::Num(-1.0));
    let s = speed_clip("s", 168, "s24", (0, 30), Keyed::Num(0.5));
    let total = s.start + s.len();
    let items = [a, b, r, s].into_iter().map(Item::Clip).collect();
    sequence.tracks.insert(1, video_track("tv2", items));
    let seq_id = sequence.id.clone();
    let project_dir = tmp.0.join("다른 rate project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let built = Built {
        tmp: TempDir(tmp.0.join("unused")),
        project_dir,
        state: State::new(project, vec![sequence]),
        seq_id,
    };
    let frames = |chunk_sec: f64, name: &'static str| {
        let built = &built;
        async move {
            let out = built.project_dir.join(name);
            render(built, &out, chunk_sec).await.unwrap();
            let r = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
                .args(["-v", "error", "-i"])
                .arg(&out)
                .args([
                    "-vf",
                    "scale=320:180",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "gray",
                    "-",
                ])
                .output()
                .unwrap();
            r.stdout
                .chunks(320 * 180)
                .map(|f| coded(f, (0, 320), (0, 180)).unwrap_or(-1))
                .collect::<Vec<i64>>()
        }
    };
    let one = frames(100.0, "한 번 one.mp4").await;
    let chunked = frames(0.4, "조각 chunked.mp4").await;
    assert_eq!(one.len() as i64, total);
    // Every frame shows a coded source frame, the first one source frame 0: renders that both lost the picture would
    // otherwise agree.
    assert_eq!(one[0], 0, "{one:?}");
    assert!(!one.contains(&-1), "a frame without its code: {one:?}");
    let bad: Vec<(usize, i64, i64)> = (0..one.len())
        .filter(|&t| one[t] != chunked[t])
        .map(|t| (t, one[t], chunked[t]))
        .collect();
    assert!(
        bad.is_empty(),
        "(frame, one chunk, 12-frame chunks): {bad:?}"
    );
    let forward: Vec<i64> = one[72..120].to_vec();
    let mut backward: Vec<i64> = one[120..168].to_vec();
    backward.reverse();
    assert_eq!(
        backward, forward,
        "the reversed clip is the 1x clip backwards"
    );
}

/// A mask whose frames alternate halves by source frame keeps, on every frame of a slowed and of two reversed clips,
/// the half of the source frame shown (its level there), and nothing where the mask does not reach (source frames
/// before 16).
#[tokio::test(flavor = "multi_thread")]
async fn masked_speed_clip_mask_follows_the_time_map() {
    prerequisites().await;
    let tmp = TempDir::new();
    // The mask covers source frames 16..64: its frame N is source frame N + 16.
    let mask_file = parity_mask(&tmp, "마스크 mask.mkv", 48, 16).await;
    let mut k = asset("k", &mask_file, AssetKind::Video, 48);
    k.role = Some("mask".into());
    k.of = Some("src".into());
    k.mask_from_sec = Some(16.0 / 30.0);
    k.mask_to_sec = Some(64.0 / 30.0);
    let masked = |mut c: ClipItem| {
        c.mask = Some(ovs_project::Mask {
            asset: "k".into(),
            invert: false,
            feather: 0.0,
            grow: 0.0,
        });
        c
    };
    let a = masked(speed_clip("slow", 0, "src", (10, 30), Keyed::Num(0.5)));
    let b = masked(speed_clip(
        "back",
        a.len(),
        "src",
        (20, 40),
        Keyed::Num(-0.5),
    ));
    let c = masked(speed_clip(
        "back2",
        a.len() + b.len(),
        "src",
        (8, 24),
        Keyed::Num(-1.0),
    ));
    let clips = vec![a, b, c];
    let want = want_frames(&clips);
    let built = speed_project(&tmp, clips, false, Some(k)).await;
    let frames = render_speed(&built, 60.0).await;
    assert_eq!(frames.len(), want.len());
    let mut bad = vec![];
    for (t, f) in frames.iter().enumerate() {
        let (l, r) = (
            coded(f, (40, 120), (0, 180)),
            coded(f, (200, 280), (0, 180)),
        );
        let s = want[t];
        let kept = match s {
            ..16 => (None, None),
            _ if s % 2 == 0 => (Some(s), None),
            _ => (None, Some(s)),
        };
        if (l, r) != kept {
            bad.push((t, s, l, r));
        }
    }
    assert!(
        bad.is_empty(),
        "(frame, source frame, left, right): {bad:?}"
    );
}

/// Making a reversed intermediate moves the bar piece by piece, in its own stage between the scenes and the video; a
/// second render finds it in the cache and has no reversing to do.
#[tokio::test(flavor = "multi_thread")]
async fn progress_advances_while_a_clip_is_reversed() {
    prerequisites().await;
    let tmp = TempDir::new();
    // Backwards over 64 frames: three one-second pieces.
    let b = speed_project(
        &tmp,
        vec![speed_clip("rev", 0, "src", (0, 64), Keyed::Num(-1.0))],
        false,
        None,
    )
    .await;
    let collect = |mut rx: mpsc::Receiver<Progress>| {
        tokio::spawn(async move {
            let mut seen = vec![];
            while let Some(p) = rx.recv().await {
                seen.push(p);
            }
            seen
        })
    };
    let run = |name: &'static str| {
        let (r, rx) = req(&b, &b.project_dir.join(name), 60.0);
        let seen = collect(rx);
        async move {
            let _permit = RENDERS.acquire().await.unwrap();
            render_timeline(r).await.unwrap();
            seen.await.unwrap()
        }
    };
    let seen = run("first.mp4").await;
    for w in seen.windows(2) {
        assert!(
            w[1].overall + 1e-12 >= w[0].overall,
            "{:?} after {:?}",
            w[1],
            w[0]
        );
    }
    let speed: Vec<&Progress> = seen
        .iter()
        .filter(|p| p.stage == RenderStage::Speed)
        .collect();
    let inside: Vec<f64> = speed
        .iter()
        .map(|p| p.frac)
        .filter(|f| *f > 0.0 && *f < 1.0)
        .collect();
    assert!(inside.len() >= 2, "pieces report progress: {speed:?}");
    assert!(inside.windows(2).all(|w| w[1] > w[0]), "{inside:?}");
    let (first, last) = (speed[0].overall, speed.last().unwrap().overall);
    assert!(
        last > first,
        "the reverse is work on the bar: {first} -> {last}"
    );
    let stage_at = |s: RenderStage| seen.iter().position(|p| p.stage == s).unwrap();
    assert!(stage_at(RenderStage::Speed) > stage_at(RenderStage::Scenes));
    assert!(stage_at(RenderStage::Speed) < stage_at(RenderStage::Video));
    // Cached now: the stage passes in one step, no pieces.
    let again = run("second.mp4").await;
    assert!(
        again
            .iter()
            .filter(|p| p.stage == RenderStage::Speed)
            .all(|p| p.frac == 0.0 || p.frac == 1.0),
        "{again:?}"
    );
}

/// A clip on a 1x → 0.25x ramp whose x is keyed (in source frames) over a lower picture slow to draw, then one whose
/// left crop is keyed: on every frame the left edge is where the key time puts it (the overlay's position and a filter
/// in the layer's own chain alike).
#[tokio::test(flavor = "multi_thread")]
async fn a_ramp_clip_with_a_keyed_move_is_frame_exact() {
    prerequisites().await;
    let tmp = TempDir::new();
    let white = tmp.0.join("흰색 white.mkv");
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=white:s=320x180:r=30",
            "-frames:v",
            "64",
            "-c:v",
            "ffv1",
        ],
        &white,
    )
    .await;
    let mut c = half(speed_clip("moving", 0, "w", (0, 60), ramp(1.0, 0.25, 40)));
    // One project pixel a source frame. The render places the picture on whole pixels of its 960 px frame, read back
    // at 320 px: within a pixel and a half.
    c.transform.x = linear(0.0, 60.0, 60);
    let mut d = half(speed_clip(
        "cropped",
        c.len(),
        "w",
        (0, 60),
        ramp(1.0, 0.25, 40),
    ));
    // The picture is 160 px wide at half size: the same left edges by cropping 60 px of it away.
    d.transform.crop_left = Some(linear(0.0, 60.0 / 160.0, 60));
    let mut want: Vec<f64> = (0..c.len())
        .map(|t| 80.0 + ovs_render::compose::values::clip_values_at(&c, t as f64).x)
        .collect();
    want.extend((0..d.len()).map(|t| {
        80.0 + 160.0
            * ovs_render::compose::values::clip_values_at(&d, (d.start + t) as f64).crop_left
    }));
    let mut b = speed_project(&tmp, vec![c, d], true, None).await;
    b.state.project.assets.insert(
        "w".into(),
        asset("w", &white.to_string_lossy(), AssetKind::Video, 64),
    );
    let frames = render_speed(&b, 60.0).await;
    assert_eq!(frames.len(), want.len());
    let bad: Vec<(usize, f64, Option<usize>)> = frames
        .iter()
        .enumerate()
        .map(|(t, f)| (t, want[t], (0..320).find(|&x| f[90 * 320 + x] > 160)))
        .filter(|(_, w, got)| got.is_none_or(|g| (g as f64 - w).abs() > 1.5))
        .collect();
    assert!(bad.is_empty(), "(frame, want left edge, got): {bad:?}");
}

/// A keyed move on a clip whose source rate is not the project's, over a lower picture slow to draw: the layer's `fps`
/// repeats source frames in bursts that queue at the overlay, and its position must still land on every frame (the
/// overlay's commands ride on its canvas, not in the layer's chain). `src_fps` into a project at `fps`; the square
/// moves 2 px a frame.
async fn keyed_move_from_another_rate(src_fps: u32, fps: u32) {
    prerequisites().await;
    let tmp = TempDir::new();
    let src = tmp.0.join(format!("네모 square {src_fps}.mkv"));
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            &format!(
                "color=black:s=320x180:r={src_fps},drawbox=x=144:y=74:w=32:h=32:color=white:t=fill"
            ),
            "-t",
            "3",
            "-c:v",
            "ffv1",
        ],
        &src,
    )
    .await;
    let slow = slow_png(&tmp, "slow 느림.png", false).await;
    let (mut project, mut sequence) = create_project(
        "t",
        CreateProjectOpts {
            fps: Some(fps as f64),
            width: Some(320),
            height: Some(180),
        },
    );
    let n = fps as i64;
    let mut a = asset("q", &src.to_string_lossy(), AssetKind::Video, 3 * n);
    a.src_fps = Some(src_fps as f64);
    project.assets.insert("q".into(), a);
    project.assets.insert("s".into(), image_asset("s", &slow));
    sequence.tracks[0]
        .items
        .push(image_clip("under", 0, "s", n, |_| {}));
    let Item::Clip(mut top) = clip("move", 0, "q", n) else {
        unreachable!()
    };
    top.transform.x = linear(0.0, 2.0 * (n - 1) as f64, n - 1);
    sequence
        .tracks
        .insert(1, video_track("tv2", vec![Item::Clip(top)]));
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let out = render_project_size(&tmp, &state, &seq_id, n).await;
    let edges = left_edges(&grey_frames(&out).await);
    let want: Vec<Option<usize>> = (0..n as usize).map(|t| Some(144 + 2 * t)).collect();
    assert_eq!(edges, want);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_keyed_move_from_a_24_fps_source_in_a_30_fps_project_is_frame_exact() {
    keyed_move_from_another_rate(24, 30).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_keyed_move_from_a_25_fps_source_in_a_60_fps_project_is_frame_exact() {
    keyed_move_from_another_rate(25, 60).await;
}

// --- Clip speed (stage 2, Task 10): the render's sound keeps its pitch and its place ------------------------------

/// A stereo 48 kHz sound of `secs` seconds from an `aevalsrc` expression; with `picture`, a 320×180 grey video of the
/// same length around it (a video clip with sound).
async fn sound_source(tmp: &TempDir, name: &str, expr: &str, secs: u32, picture: bool) -> String {
    let out = tmp.0.join(name);
    let sound = format!("aevalsrc='{expr}':s=48000:c=stereo:d={secs}");
    let mut args: Vec<String> = vec![];
    if picture {
        args.extend(
            [
                "-f",
                "lavfi",
                "-i",
                &format!("color=gray:s=320x180:r=30:d={secs}"),
            ]
            .map(String::from),
        );
    }
    args.extend(["-f", "lavfi", "-i", &sound].map(String::from));
    if picture {
        args.extend(["-c:v", "ffv1"].map(String::from));
    }
    args.extend(["-c:a", "pcm_s16le"].map(String::from));
    ffmpeg_make(&args.iter().map(String::as_str).collect::<Vec<_>>(), &out).await;
    out.to_string_lossy().into_owned()
}

/// One 10 ms burst of 1 kHz at 1.0 s of the source.
const CLICK_AT_1S: &str = "if(between(t,1,1.01),0.9*sin(2*PI*1000*t),0)";

/// A project (320×180, 30 fps, 48 kHz) of `assets` with each of `tracks`' clips on an audio track of its own (or on
/// V1 when the clip's asset is a video).
pub(crate) fn sound_built(tmp: TempDir, assets: Vec<Asset>, tracks: Vec<ClipItem>) -> Built {
    let project_dir = tmp.0.join("소리 project");
    std::fs::create_dir_all(&project_dir).unwrap();
    let (mut project, mut sequence) = project_320();
    for a in assets {
        project.assets.insert(a.id.clone(), a);
    }
    for (k, c) in tracks.into_iter().enumerate() {
        if project.assets[&c.asset].kind == AssetKind::Video {
            sequence.tracks[0].items.push(Item::Clip(c));
        } else {
            sequence
                .tracks
                .push(audio_track(&format!("s{k}"), vec![Item::Clip(c)]));
        }
    }
    let seq_id = sequence.id.clone();
    Built {
        tmp,
        project_dir,
        state: State::new(project, vec![sequence]),
        seq_id,
    }
}

pub(crate) fn sound_asset(id: &str, path: &str, secs: i64) -> Asset {
    asset(id, path, AssetKind::Audio, secs * 30)
}

/// Renders `b` with `render_timeline` in `chunk_sec` chunks and reads the render's own sound (the joined slices,
/// before the loudness pass and AAC, so levels are the mix's): the left channel at 48 kHz.
async fn render_joined_sound(b: &Built, chunk_sec: f64) -> Vec<f32> {
    let out = b.project_dir.join("결과 out.mp4");
    render(b, &out, chunk_sec).await.unwrap();
    let joined = b.render_dir().join("audio-joined.wav");
    let r = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(&joined)
        .args(["-ac", "2", "-ar", "48000", "-f", "f32le", "-"])
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    r.stdout
        .as_chunks::<8>()
        .0
        .iter()
        .map(|s| f32::from_le_bytes([s[0], s[1], s[2], s[3]]))
        .collect()
}

/// The loud part (above half the loudest sample) of `s` between `a` and `b` seconds: (first, last, loudest) in
/// seconds.
fn burst_in(s: &[f32], (a, b): (f64, f64)) -> (f64, f64, f64) {
    let (i0, i1) = (
        (a * 48000.0) as usize,
        ((b * 48000.0) as usize).min(s.len()),
    );
    let part = &s[i0..i1];
    let (peak_at, peak) =
        part.iter().enumerate().fold(
            (0, 0f32),
            |m, (i, v)| if v.abs() > m.1 { (i, v.abs()) } else { m },
        );
    assert!(peak > 0.1, "no burst in {a}..{b} s (loudest {peak})");
    let first = part.iter().position(|v| v.abs() > peak / 2.0).unwrap();
    let last = part.iter().rposition(|v| v.abs() > peak / 2.0).unwrap();
    let sec = |i: usize| (i0 + i) as f64 / 48000.0;
    (sec(first), sec(last), sec(peak_at))
}

/// The timeline time (seconds) at which clip `c` plays source time `src_sec`, by its time map.
fn when_played(c: &ClipItem, src_sec: f64) -> f64 {
    let tm = c.speed_map().unwrap().prepare();
    let k = src_sec * 30.0;
    let ahead = |t: f64| {
        if tm.reverse() {
            tm.key_time(t) + 1.0 <= k
        } else {
            tm.key_time(t) >= k
        }
    };
    let (mut lo, mut hi) = (0.0, c.len() as f64);
    assert!(ahead(hi), "the clip never plays {src_sec} s");
    for _ in 0..60 {
        let mid = (lo + hi) / 2.0;
        if ahead(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    (c.start as f64 + hi) / 30.0
}

/// A ramp from 1x to 0.5x that starts at timeline frame 40, rendered in two-second chunks (a boundary at frame 60
/// between the clip's start and the click), mixed with a quiet tone on another track: the click of source 1.0 s lands
/// within a frame of the timeline time the map plays it, and the tone goes on under it.
#[tokio::test(flavor = "multi_thread")]
async fn ramp_sound_click_lands_on_its_frame() {
    prerequisites().await;
    let tmp = TempDir::new();
    // The click over a quiet 1.5 kHz tone, which the ramp plays on at its pitch.
    let under = format!("{CLICK_AT_1S}+0.1*sin(2*PI*1500*t)");
    let click = sound_source(&tmp, "딸깍 click.wav", &under, 3, false).await;
    let hum = sound_source(&tmp, "hum 낮은.wav", "0.05*sin(2*PI*300*t)", 5, false).await;
    let ramp_clip = speed_clip("ramp", 40, "c", (0, 90), ramp(1.0, 0.5, 40));
    let Item::Clip(bed) = clip("bed", 0, "h", 150) else {
        unreachable!()
    };
    let want = when_played(&ramp_clip, 1.005);
    assert!(
        want > 2.2,
        "the click comes after the chunk boundary: {want}"
    );
    let b = sound_built(
        tmp,
        vec![sound_asset("c", &click, 3), sound_asset("h", &hum, 5)],
        vec![ramp_clip, bed],
    );
    let s = render_joined_sound(&b, 2.0).await;
    let (first, last, _) = burst_in(&s, (1.4, 4.0));
    let centre = (first + last) / 2.0;
    assert!(
        (centre - want).abs() < 1.0 / 30.0,
        "click at {centre} s, the map plays it at {want} s"
    );
    // Stretched (0.5x-ish there) and smeared by atempo's windows (about 43 ms), but not past two frames.
    assert!(last - first < 2.0 / 30.0, "{first}..{last}");
    // The bed plays on beside it, at its level, on both sides of the chunk boundary.
    for t in [0.5, 1.9, 2.1, 4.5] {
        let a = amplitude(window(&s, t), 300.0);
        assert!((a - 0.05).abs() < 0.005, "300 Hz at {t} s: {a}");
    }
    // The ramp's own sound runs on across the boundaries at 2 s and 4 s: its slices of the speed sound join.
    for t in [1.99, 1.995, 2.0, 2.01, 3.99, 3.995, 4.0, 4.01] {
        let a = amplitude(window(&s, t), 1500.0);
        assert!((a - 0.1).abs() < 0.01, "1.5 kHz at {t} s: {a}");
    }
}

/// A video clip with sound, played backwards at 1x from timeline frame 30 (a chunk boundary at frame 60 inside it): a
/// burst that swells over source 1.0..1.2 s is heard fading, at the timeline time the map plays it.
#[tokio::test(flavor = "multi_thread")]
async fn reverse_sound_plays_backwards() {
    prerequisites().await;
    let tmp = TempDir::new();
    let swell = "if(between(t,1,1.2),4*(t-1)*sin(2*PI*1000*t),0)";
    let src = sound_source(&tmp, "거꾸로 swell.mkv", swell, 3, true).await;
    let mut v = asset("v", &src, AssetKind::Video, 90);
    v.has_audio = true;
    let rev = speed_clip("rev", 30, "v", (0, 90), Keyed::Num(-1.0));
    let (a, b_) = (when_played(&rev, 1.2), when_played(&rev, 1.0));
    assert!(a < b_ && a > 2.0, "{a} {b_}");
    let b = sound_built(tmp, vec![v], vec![rev]);
    let s = render_joined_sound(&b, 2.0).await;
    let (first, last, loudest) = burst_in(&s, (1.5, 4.0));
    // Backwards: loudest first, then fading.
    assert!(
        loudest < (first + last) / 2.0,
        "loudest at {loudest} s in {first}..{last}"
    );
    assert!((first - a).abs() < 1.0 / 30.0, "starts {first}, want {a}");
    assert!(last < b_ + 1.0 / 30.0, "ends {last}, want before {b_}");
}

/// Constant speeds through `atempo`: a 1 kHz tone at 2x (its volume keyed in source frames) keeps its pitch, its
/// fade lands on its timeline times and it ends with the clip; a click at 0.5x after it lands where the map plays it,
/// across a chunk boundary; a 3 kHz tone on another track plays on, untouched.
#[tokio::test(flavor = "multi_thread")]
async fn constant_speed_sound_keeps_its_pitch_length_and_place() {
    prerequisites().await;
    let tmp = TempDir::new();
    let tone_src = sound_source(&tmp, "음 tone.wav", "0.3*sin(2*PI*1000*t)", 3, false).await;
    let click = sound_source(&tmp, "딸깍 click.wav", CLICK_AT_1S, 3, false).await;
    let other = sound_source(&tmp, "다른 other.wav", "0.1*sin(2*PI*3000*t)", 6, false).await;
    let hum = sound_source(&tmp, "긴 hum.wav", "0.2*sin(2*PI*1500*t)", 3, false).await;
    // 2x over the tone's 90 frames: 45 frames; its volume −30 → 0 dB over source frames 0..60 (the first second).
    let mut fast = speed_clip("fast", 0, "t", (0, 90), Keyed::Num(2.0));
    fast.volume_db = linear(-30.0, 0.0, 60);
    assert_eq!(fast.len(), 45);
    let slow = speed_clip("slow", 45, "c", (0, 60), Keyed::Num(0.5));
    let want_click = when_played(&slow, 1.005);
    assert!((want_click - (1.5 + 2.01)).abs() < 1e-6, "{want_click}");
    let Item::Clip(bed) = clip("bed", 0, "o", 165) else {
        unreachable!()
    };
    // A 1.5 kHz tone at half speed from frame 30 to 150, over the chunk boundaries at 2 s and 4 s.
    let long = speed_clip("long", 30, "h", (0, 60), Keyed::Num(0.5));
    let b = sound_built(
        tmp,
        vec![
            sound_asset("t", &tone_src, 3),
            sound_asset("c", &click, 3),
            sound_asset("o", &other, 6),
            sound_asset("h", &hum, 3),
        ],
        vec![fast, slow, bed, long],
    );
    let s = render_joined_sound(&b, 2.0).await;
    // Pitch kept: 1 kHz, not 2 kHz, at full level once the fade is over (timeline 1.0..1.5 s is source 60..90).
    for t in [1.05, 1.25, 1.45] {
        let w = window(&s, t);
        let (a1, a2) = (amplitude(w, 1000.0), amplitude(w, 2000.0));
        assert!((a1 - 0.3).abs() < 0.02, "1 kHz at {t} s: {a1}");
        assert!(a2 < 0.01, "2 kHz at {t} s: {a2}");
    }
    // The fade, keyed in source frames, at 2x: source frame 2t (timeline frame t).
    for (t, want) in [(0.25, -22.5), (0.5, -15.0), (0.75, -7.5)] {
        let got = db(amplitude(window(&s, t), 1000.0) / 0.3);
        assert!(
            (got - want).abs() < 0.5,
            "1 kHz at {t} s: {got} dB, want {want}"
        );
    }
    // It ends with the clip (1.5 s), not with the source (3 s).
    let after = amplitude(window(&s, 1.55), 1000.0);
    assert!(after < 0.01, "1 kHz after the clip: {after}");
    // The click at half speed: on its place, longer (atempo's windows smear it, within two frames), still 1 kHz.
    let (first, last, _) = burst_in(&s, (1.6, 5.4));
    let centre = (first + last) / 2.0;
    assert!(
        (centre - want_click).abs() < 1.0 / 30.0,
        "click at {centre} s, want {want_click} s"
    );
    assert!(
        (0.012..2.0 / 30.0).contains(&(last - first)),
        "{first}..{last}"
    );
    // Still 1 kHz where it is loudest (atempo may repeat a short sound in parts at half speed).
    let (a1, a05) = (0..((last - first) / 0.005) as usize)
        .map(|k| {
            let w = window(&s, first + k as f64 * 0.005);
            (amplitude(w, 1000.0), amplitude(w, 500.0))
        })
        .fold((0.0, 0.0), |m, a| if a.0 > m.0 { a } else { m });
    assert!(a1 > 0.5 && a1 > 5.0 * a05, "1 kHz {a1}, 500 Hz {a05}");
    // The half-speed tone runs on across each chunk boundary: no dip where one slice ends and the next begins. (Its
    // first 50 ms swell in: the source starts there, and atempo starts from silence.)
    for t in [
        1.06, 1.98, 1.99, 1.995, 2.0, 2.01, 2.5, 3.99, 3.995, 4.0, 4.01, 4.9,
    ] {
        let a = amplitude(window(&s, t), 1500.0);
        assert!((a - 0.2).abs() < 0.01, "1.5 kHz at {t} s: {a}");
    }
    // The other track, on both sides of every boundary.
    for t in [0.3, 1.45, 1.55, 1.99, 2.01, 3.0, 5.0] {
        let a = amplitude(window(&s, t), 3000.0);
        assert!((a - 0.1).abs() < 0.005, "3 kHz at {t} s: {a}");
    }
}

/// Making a ramp's sound moves the bar in the speed stage (after the scenes, before the video); once it is in the cache
/// the stage is no work.
#[tokio::test(flavor = "multi_thread")]
async fn a_speed_sound_is_work_on_the_bar_once() {
    prerequisites().await;
    let tmp = TempDir::new();
    let click = sound_source(&tmp, "딸깍 click.wav", CLICK_AT_1S, 3, false).await;
    let ramp_clip = speed_clip("ramp", 0, "c", (0, 90), ramp(1.0, 0.5, 40));
    let b = sound_built(tmp, vec![sound_asset("c", &click, 3)], vec![ramp_clip]);
    let run = |name: &'static str| {
        let (r, mut rx) = req(&b, &b.project_dir.join(name), 60.0);
        let seen = tokio::spawn(async move {
            let mut seen = vec![];
            while let Some(p) = rx.recv().await {
                seen.push(p);
            }
            seen
        });
        async move {
            let _permit = RENDERS.acquire().await.unwrap();
            render_timeline(r).await.unwrap();
            seen.await.unwrap()
        }
    };
    let speed_of = |seen: &[Progress]| -> Vec<f64> {
        seen.iter()
            .filter(|p| p.stage == RenderStage::Speed)
            .map(|p| p.overall)
            .collect()
    };
    let seen = run("first.mp4").await;
    let speed = speed_of(&seen);
    assert!(
        speed.last().unwrap() > speed.first().unwrap(),
        "the sound is work on the bar: {speed:?}"
    );
    let stage_at = |s: RenderStage| seen.iter().position(|p| p.stage == s).unwrap();
    assert!(stage_at(RenderStage::Speed) > stage_at(RenderStage::Scenes));
    assert!(stage_at(RenderStage::Speed) < stage_at(RenderStage::Video));
    let again = speed_of(&run("second.mp4").await);
    assert!(
        again.iter().all(|o| *o == again[0]),
        "cached: no work {again:?}"
    );
}

/// Pruning the speed caches while a render runs (as if every file were old and unused, again and again) never takes a
/// reversed intermediate or a speed sound the render is about to read: the render holds them from before it first
/// looks them up until it ends, and pruning re-checks under the same lock. Once it has ended, they go like any other.
#[tokio::test(flavor = "multi_thread")]
async fn pruning_during_a_render_leaves_its_speed_media() {
    use ovs_render::speed_media::{media_held, prune_media};
    use std::sync::atomic::{AtomicBool, Ordering};
    prerequisites().await;
    let tmp = TempDir::new();
    let swell = "0.5*sin(2*PI*440*t)";
    let src = sound_source(&tmp, "정리 원본 prune.mkv", swell, 3, true).await;
    let mut v = asset("v", &src, AssetKind::Video, 90);
    v.has_audio = true;
    // Backwards (a reversed intermediate) with its sound (a speed WAV), in several chunks.
    let rev = speed_clip("rev", 0, "v", (0, 64), Keyed::Num(-1.0));
    let b = sound_built(tmp, vec![v], vec![rev]);
    let speed = b.project_dir.join("cache").join("speed");
    let prune_all = {
        let speed = speed.clone();
        move || {
            for ext in ["mkv", "wav"] {
                prune_media(&speed, ext, 0, 0, Duration::ZERO, &HashSet::new());
            }
        }
    };
    let done = Arc::new(AtomicBool::new(false));
    let pruner = {
        let (done, prune_all, speed) = (done.clone(), prune_all.clone(), speed.clone());
        std::thread::spawn(move || {
            let mut seen_held = false;
            while !done.load(Ordering::SeqCst) {
                if let Ok(rd) = std::fs::read_dir(&speed) {
                    seen_held |= rd.flatten().any(|e| media_held(&e.path()));
                }
                prune_all();
                std::thread::sleep(Duration::from_millis(2));
            }
            seen_held
        })
    };
    let out = b.project_dir.join("정리 중 pruned.mp4");
    let rendered = {
        let _permit = RENDERS.acquire().await.unwrap();
        let (r, rx) = req(&b, &out, 0.4);
        drop(rx);
        render_timeline(r).await
    };
    done.store(true, Ordering::SeqCst);
    let seen_held = pruner.join().unwrap();
    rendered.expect("the render keeps its speed media while pruning runs");
    assert!((duration(&out).await - 64.0 / 30.0).abs() < 0.1);
    assert!(seen_held, "the render held its speed media while it ran");
    // Ended: nothing is held, and the files go like any other.
    let left = || -> Vec<PathBuf> {
        std::fs::read_dir(&speed)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "mkv" || e == "wav"))
            .collect()
    };
    assert!(left().iter().all(|p| !media_held(p)));
    prune_all();
    assert_eq!(left(), Vec::<PathBuf>::new());
}

/// The largest step between two neighbouring samples of `s` within `half` samples of `n`, leaving out the three on
/// each side of it; and the step at `n` itself.
fn steps_around(s: &[f32], n: usize, half: usize) -> (f32, f32) {
    let at = (s[n] - s[n - 1]).abs();
    let elsewhere = (n - half..n + half)
        .filter(|k| k.abs_diff(n) > 3)
        .map(|k| (s[k] - s[k - 1]).abs())
        .fold(0f32, f32::max);
    (at, elsewhere)
}

/// A chord (five partials) under clips at 0.5x and 2x, from source 0 and from mid-source, in one-second chunks: where a
/// chunk ends inside a clip its sound steps no more than it does anywhere near (a stretch per chunk restarted atempo
/// there: steps of 0.06-0.24 against at most 0.018 elsewhere).
#[tokio::test(flavor = "multi_thread")]
async fn constant_speed_sound_runs_on_across_chunk_joins() {
    prerequisites().await;
    let tmp = TempDir::new();
    let chord = "0.08*sin(2*PI*220*t)+0.06*sin(2*PI*277.18*t)+0.06*sin(2*PI*329.63*t)+0.05*sin(2*PI*440*t)+0.03*sin(2*PI*660*t)";
    let src = sound_source(&tmp, "화음 chord.wav", chord, 15, false).await;
    // Each 60 frames long, one after another; chunk boundaries at 30, 90, 150 and 210 fall inside them.
    let clips = vec![
        speed_clip("a", 0, "c", (0, 30), Keyed::Num(0.5)),
        speed_clip("b", 60, "c", (300, 420), Keyed::Num(2.0)),
        speed_clip("c", 120, "c", (0, 120), Keyed::Num(2.0)),
        speed_clip("d", 180, "c", (300, 330), Keyed::Num(0.5)),
    ];
    for c in &clips {
        assert_eq!(c.len(), 60, "{}", c.id);
    }
    let mut seq = clips.into_iter();
    let first = seq.next().unwrap();
    let mut b = sound_built(tmp, vec![sound_asset("c", &src, 15)], vec![first]);
    let track = b.seq_mut().tracks.last_mut().unwrap();
    track.items.extend(seq.map(Item::Clip));
    let s = render_joined_sound(&b, 1.0).await;
    for frame in [30usize, 90, 150, 210] {
        let n = frame * 1600;
        let (at, elsewhere) = steps_around(&s, n, 12_000);
        assert!(
            elsewhere > 0.005 && at <= 1.5 * elsewhere,
            "frame {frame}: step {at} at the chunk join, at most {elsewhere} around it"
        );
    }
    // A clip from mid-source starts at its full level (its sound is made after a lead of the source before it), as
    // a clip without speed does; atempo alone swells in over some 40 ms.
    for start in [2.0, 6.0] {
        let (first, later) = (rms(window(&s, start)), rms(window(&s, start + 0.2)));
        assert!(first > 0.8 * later, "at {start} s: {first} against {later}");
    }
}

/// A 1 kHz sine on clips without speed that start between whole milliseconds (frames 1 and 32: 33.333 ms and
/// 1066.667 ms), in one-second chunks: the sine runs on across each chunk boundary inside them with no phase jump
/// (placed to the whole millisecond, the part before the boundary sat 16 samples early, a third of a cycle).
#[tokio::test(flavor = "multi_thread")]
async fn sound_without_speed_runs_on_across_chunk_joins() {
    prerequisites().await;
    let tmp = TempDir::new();
    let src = sound_source(&tmp, "사인 sine.wav", "0.5*sin(2*PI*1000*t)", 10, false).await;
    let Item::Clip(a) = clip("a", 1, "s", 28) else {
        unreachable!()
    };
    let Item::Clip(mut b) = clip("b", 32, "s", 160) else {
        unreachable!()
    };
    b.r#in = 30;
    let b_item = Item::Clip(b);
    let mut built = sound_built(tmp, vec![sound_asset("s", &src, 10)], vec![a]);
    built
        .seq_mut()
        .tracks
        .last_mut()
        .unwrap()
        .items
        .push(b_item);
    let s = render_joined_sound(&built, 1.0).await;
    // Clip a ends at frame 29 (before the boundary at 30); clip b crosses the boundaries at 60, 90 and 120.
    for frame in [60usize, 90, 120] {
        let n = frame * 1600;
        let (at, elsewhere) = steps_around(&s, n, 4_800);
        assert!(
            elsewhere > 0.05 && at <= 1.05 * elsewhere,
            "frame {frame}: step {at} at the chunk join, at most {elsewhere} around it"
        );
    }
    // And the sine is where the timeline puts it: clip b's first sample (source sample 48000, a zero of the sine) at
    // 1066.667 ms, sample 51200; the first one above zero after it.
    let first = s.iter().skip(51_000).position(|v| v.abs() > 1e-4).unwrap() + 51_000;
    assert_eq!(first, 51_201, "clip b starts on its sample");
}

/// A constant 0.5x and a 0.5x written as a ramp that never changes (`[0.5, 0.5]`) sound the same: the click lands at
/// the same point of each clip, at the same level.
#[tokio::test(flavor = "multi_thread")]
async fn a_constant_speed_and_an_even_ramp_sound_the_same() {
    prerequisites().await;
    let tmp = TempDir::new();
    let click = sound_source(&tmp, "딸깍 click.wav", CLICK_AT_1S, 3, false).await;
    let plain = speed_clip("plain", 0, "c", (0, 60), Keyed::Num(0.5));
    let even = speed_clip("even", 120, "c", (0, 60), ramp(0.5, 0.5, 10));
    assert_eq!((plain.len(), even.len()), (120, 120));
    let mut b = sound_built(tmp, vec![sound_asset("c", &click, 3)], vec![plain]);
    b.seq_mut()
        .tracks
        .last_mut()
        .unwrap()
        .items
        .push(Item::Clip(even));
    let s = render_joined_sound(&b, 2.0).await;
    let peak = |a: f64, b: f64| {
        let w = &s[(a * 48000.0) as usize..(b * 48000.0) as usize];
        w.iter().fold(0f32, |m, v| m.max(v.abs()))
    };
    let (f1, _, _) = burst_in(&s, (0.5, 3.9));
    let (f2, _, _) = burst_in(&s, (4.5, 7.9));
    assert!((f1 - 2.0).abs() < 1.0 / 30.0, "{f1}");
    assert!(
        ((f2 - 4.0) - f1).abs() < 0.003,
        "onsets {f1} and {} s into their clips",
        f2 - 4.0
    );
    let (p1, p2) = (peak(0.5, 3.9), peak(4.5, 7.9));
    assert!((p1 - p2).abs() < 0.05 * p1, "levels {p1} {p2}");
}

// --- Effect pages (stage 3, Task 10): the render places each clip's cached span ------------------------------------

/// The built scene package the effect host needs, checked loudly.
fn effect_prerequisites() {
    for f in ["effect-host.js", "effect-runtime.js"] {
        let p = repo_root().join("packages/scene/dist").join(f);
        assert!(
            p.is_file(),
            "{} not found: run `pnpm --filter @ovs/scene build` first",
            p.display()
        );
    }
}

/// Every frame of `file` decoded at 320x180 in `fmt` (`rgba` or `rgb24`).
fn frames_of(file: &Path, fmt: &str) -> Vec<Vec<u8>> {
    let out = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(file)
        .args(["-f", "rawvideo", "-pix_fmt", fmt, "-"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let n = if fmt == "rgba" { 4 } else { 3 };
    out.stdout
        .chunks(320 * 180 * n)
        .map(|c| c.to_vec())
        .collect()
}

/// An RGBA frame over black, as RGB.
fn rgba_over_black(f: &[u8]) -> Vec<u8> {
    f.chunks(4)
        .flat_map(|p| {
            let a = p[3] as u32;
            (0..3).map(move |i| ((p[i] as u32 * a + 127) / 255) as u8)
        })
        .collect()
}

/// The mean of a 16x16 block of an RGB 320x180 frame whose top left is (x, y).
fn block(f: &[u8], x: usize, y: usize) -> f64 {
    let mut s = 0.0;
    for yy in y..y + 16 {
        for xx in x..x + 16 {
            let i = (yy * 320 + xx) * 3;
            s += f[i..i + 3].iter().map(|&v| v as f64).sum::<f64>();
        }
    }
    s / (16.0 * 16.0 * 3.0)
}

/// Four corners and the middle.
const BLOCKS: [(usize, usize); 5] = [(0, 0), (304, 0), (0, 164), (304, 164), (152, 82)];

fn assert_placed(rendered: &[u8], span: &[u8], what: &str) {
    let by_hand = rgba_over_black(span);
    for (x, y) in BLOCKS {
        let (a, b) = (block(rendered, x, y), block(&by_hand, x, y));
        assert!(
            (a - b).abs() <= 2.0,
            "{what}: block ({x},{y}) rendered {a}, by hand {b}"
        );
    }
}

/// The span pictures in the project's effect cache.
fn span_pictures(project_dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(project_dir.join("cache").join("effects"))
        .map(|rd| rd.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    v.retain(|p| p.extension().is_some_and(|e| e == "mkv" || e == "mp4"));
    v.sort();
    v
}

/// A 320x180 grey video of 60 frames at 30 fps whose frame N is the level 40 + 3N all over: a frame read one off shows.
async fn level_video(tmp: &TempDir) -> String {
    let out = tmp.0.join("단계 levels.mkv");
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=black:s=320x180:r=30,format=gray,geq=lum=40+N*3",
            "-frames:v",
            "60",
            "-c:v",
            "ffv1",
        ],
        &out,
    )
    .await;
    out.to_string_lossy().into_owned()
}

/// A 320x180 project folder with a space and Korean in its name, holding `effects/비네트 vignette.html` (the built-in)
/// and the [`level_video`]; `fx` (frames 0..30, source 0..30) carries the vignette, `plain` (30..60, source 0..30)
/// nothing.
fn vignette_project(tmp: &TempDir, video: &str) -> (PathBuf, State, String) {
    let project_dir = tmp.0.join("효과 테스트 project");
    std::fs::create_dir_all(project_dir.join("effects")).unwrap();
    std::fs::copy(
        repo_root().join("playbooks/effects/vignette.html"),
        project_dir.join("effects").join("비네트 vignette.html"),
    )
    .unwrap();
    let (mut project, mut sequence) = project_320();
    project
        .assets
        .insert("g".into(), asset("g", video, AssetKind::Video, 60));
    let page = serde_json::from_value(serde_json::json!({
        "id": "v1", "effect": "effects/비네트 vignette.html", "on": true, "settings": {"amount": 0.9}
    }))
    .unwrap();
    sequence.tracks[0].items.extend([
        image_clip("fx", 0, "g", 30, |c| c.effects = Some(vec![page])),
        image_clip("plain", 30, "g", 30, |_| {}),
    ]);
    let seq_id = sequence.id.clone();
    (project_dir, State::new(project, vec![sequence]), seq_id)
}

async fn render_effects(
    project_dir: &Path,
    state: &State,
    seq_id: &str,
    out: &Path,
    chunk_sec: f64,
) -> (Result<RenderOutput, RenderError>, Vec<Progress>) {
    let _permit = RENDERS.acquire().await.unwrap();
    let (tx, mut rx) = mpsc::channel(4096);
    let r = render_timeline(TimelineRenderReq {
        project_dir: project_dir.to_path_buf(),
        state: Arc::new(state.clone()),
        seq_id: seq_id.into(),
        preset: ovs_render::sized(
            preset("preview").unwrap(),
            Some(180),
            320,
            180,
            ovs_render::Quality::High,
        ),
        out_file: out.to_path_buf(),
        chunk_sec: Some(chunk_sec),
        cancel: CancellationToken::new(),
        progress: tx,
        runtime_js: ovs_render::scene::scene_runtime_path(),
        range: None,
    })
    .await;
    let mut seen = vec![];
    while let Ok(p) = rx.try_recv() {
        seen.push(p);
    }
    (r, seen)
}

/// A clip with the vignette renders through its cached span: frame 10 of the output is the span's frame 10 placed by
/// hand, the plain clip after it is untouched, and the progress has an effects stage. A second render in other chunks
/// reads its spans from inside the first one's (no page opened), and pruning keeps them (their keys are in use).
#[tokio::test(flavor = "multi_thread")]
async fn page_effects_render_from_their_cache() {
    prerequisites().await;
    effect_prerequisites();
    let tmp = TempDir::new();
    let video = level_video(&tmp).await;
    let (project_dir, state, seq_id) = vignette_project(&tmp, &video);

    let out1 = tmp.0.join("out 1.mp4");
    let (r, seen) = render_effects(&project_dir, &state, &seq_id, &out1, 1.0).await;
    let o = r.unwrap();
    assert_eq!((o.effects_drawn, o.effects_cached), (1, 0), "{o:?}");
    assert!(o.effect_pages_opened >= 1, "{o:?}");
    let stages: Vec<RenderStage> = seen.iter().map(|p| p.stage).collect();
    assert!(stages.contains(&RenderStage::Effects), "{stages:?}");
    // The effects come after the speed media and before the video.
    let (e, v) = (
        stages
            .iter()
            .position(|s| *s == RenderStage::Effects)
            .unwrap(),
        stages
            .iter()
            .position(|s| *s == RenderStage::Video)
            .unwrap(),
    );
    assert!(e < v, "{stages:?}");
    for w in seen.windows(2) {
        assert!(
            w[1].overall + 1e-12 >= w[0].overall,
            "{:?} after {:?}",
            w[1],
            w[0]
        );
    }
    let spans = span_pictures(&project_dir);
    assert_eq!(spans.len(), 1, "{spans:?}");
    let span = frames_of(&spans[0], "rgba");
    assert_eq!(span.len(), 30);
    let video = frames_of(&o.out_file, "rgb24");
    assert_eq!(video.len(), 60);
    assert_placed(&video[10], &span[10], "frame 10");
    // Source frame 10 in the middle; the vignette darkened the corners. The plain clip after it shows source frame 10
    // all over.
    let mid = block(&video[10], 152, 82);
    assert!((mid - 70.0).abs() <= 3.0, "middle of frame 10: {mid}");
    assert!(block(&video[10], 0, 0) + 20.0 < mid);
    for (x, y) in BLOCKS {
        let b = block(&video[40], x, y);
        assert!((b - 70.0).abs() <= 3.0, "plain clip block ({x},{y}) {b}");
    }

    // Half-second chunks: spans 0..15 and 15..30 are inside the cached 0..30.
    let out2 = tmp.0.join("out 2.mp4");
    let (r, _) = render_effects(&project_dir, &state, &seq_id, &out2, 0.5).await;
    let o2 = r.unwrap();
    assert_eq!(
        (o2.effects_drawn, o2.effects_cached, o2.effect_pages_opened),
        (0, 2, 0),
        "{o2:?}"
    );
    assert_eq!(span_pictures(&project_dir), spans, "no new span");
    let video2 = frames_of(&o2.out_file, "rgb24");
    assert_placed(&video2[20], &span[20], "frame 20 read from inside the span");
    let mid = block(&video2[20], 152, 82);
    assert!((mid - 100.0).abs() <= 3.0, "middle of frame 20: {mid}");
    // The first render again: every chunk is resumed (reading a span's file marks it used, which must not count as a
    // change).
    let (r, _) = render_effects(&project_dir, &state, &seq_id, &out1, 1.0).await;
    let o3 = r.unwrap();
    assert_eq!(o3.resumed, o3.chunks, "{o3:?}");
    for k in [0, 14, 15, 29] {
        assert_placed(&video2[k], &span[k], &format!("frame {k}"));
    }

    // The span is in use while the clip is on the sequence: its `.json` holds a use key pruning is given.
    let used = ovs_render::effects::effect_spans_in_use(&state, &project_dir).await;
    let info: serde_json::Value =
        serde_json::from_slice(&std::fs::read(spans[0].with_extension("json")).unwrap()).unwrap();
    let use_key = info["useKey"].as_str().unwrap();
    assert!(used.contains(use_key), "{used:?} lacks {use_key}");
    let mut without = state.clone();
    without.sequences.get_mut(&seq_id).unwrap().tracks[0]
        .items
        .retain(|i| i.id() != "fx");
    assert!(
        ovs_render::effects::effect_spans_in_use(&without, &project_dir)
            .await
            .is_empty()
    );
}

/// An effect that fails fails the render, naming the effect and the clip frame.
#[tokio::test(flavor = "multi_thread")]
async fn a_failing_effect_fails_the_render_naming_it_and_its_frame() {
    prerequisites().await;
    effect_prerequisites();
    let tmp = TempDir::new();
    let video = level_video(&tmp).await;
    let (project_dir, mut state, seq_id) = vignette_project(&tmp, &video);
    std::fs::write(
        project_dir.join("effects").join("깨짐 broken.html"),
        "<!-- ovs-effect: {\"title\":\"Broken\",\"about\":\"Throws.\",\"settings\":[]} -->\n<!doctype html><html><head></head><body><script>\nconst ctx = ovs.output.getContext('2d')\novs.onFrame((f) => { if (f === 7) throw new Error('boom at seven'); ctx.clearRect(0, 0, ovs.output.width, ovs.output.height); ctx.drawImage(ovs.input, 0, 0) })\n</script></body></html>\n",
    )
    .unwrap();
    let page: ovs_project::ClipEffect = serde_json::from_value(serde_json::json!({
        "id": "b1", "effect": "effects/깨짐 broken.html", "on": true, "settings": {}
    }))
    .unwrap();
    if let Item::Clip(c) = &mut state.sequences.get_mut(&seq_id).unwrap().tracks[0].items[0] {
        c.effects = Some(vec![page]);
    }
    let (r, _) = render_effects(&project_dir, &state, &seq_id, &tmp.0.join("out.mp4"), 1.0).await;
    let Err(e) = r else {
        panic!("the render fails")
    };
    assert_eq!(e.code(), "EffectError", "{e}");
    match &e {
        RenderError::Effect {
            path,
            frame,
            message,
        } => {
            assert_eq!(path, "effects/깨짐 broken.html");
            assert_eq!(*frame, Some(7));
            assert!(message.contains("boom at seven"), "{message}");
        }
        other => panic!("{other:?}"),
    }
}

/// `state` with the vignette on `fx` and `rev` and `ramp`: a reversed clip (source 0..30) at 0 and a 1x→0.5x ramp
/// (source 0..30) after it, both with the vignette, and the same project without the effect.
fn speed_effect_states(state: &State, seq_id: &str) -> (State, State) {
    let mut with = state.clone();
    let seq = with.sequences.get_mut(seq_id).unwrap();
    let page: ovs_project::ClipEffect = serde_json::from_value(serde_json::json!({
        "id": "v1", "effect": "effects/비네트 vignette.html", "on": true, "settings": {"amount": 0.9}
    }))
    .unwrap();
    let mut rev = speed_clip("rev", 0, "g", (0, 30), Keyed::Num(-1.0));
    rev.effects = Some(vec![page.clone()]);
    let mut ramped = speed_clip("ramp", 30, "g", (0, 30), ramp(1.0, 0.5, 30));
    ramped.effects = Some(vec![page]);
    seq.tracks[0].items = vec![Item::Clip(rev), Item::Clip(ramped)];
    let mut without = with.clone();
    for i in &mut without.sequences.get_mut(seq_id).unwrap().tracks[0].items {
        if let Item::Clip(c) = i {
            c.effects = None;
        }
    }
    (with, without)
}

/// A reversed clip and a ramp with a page effect render in a fresh project (their spans read the reversed
/// intermediate and the map as the plain render does: the middle of every frame, which the vignette leaves alone, is
/// the plain render's), and an unchanged render of the same output resumes every chunk.
#[tokio::test(flavor = "multi_thread")]
async fn reversed_and_ramped_clips_render_through_their_effects() {
    prerequisites().await;
    effect_prerequisites();
    let tmp = TempDir::new();
    let video = level_video(&tmp).await;
    let (project_dir, state, seq_id) = vignette_project(&tmp, &video);
    let (with, without) = speed_effect_states(&state, &seq_id);

    let out = tmp.0.join("speed 효과.mp4");
    let (r, _) = render_effects(&project_dir, &with, &seq_id, &out, 1.0).await;
    let o = r.unwrap();
    assert!(o.effects_drawn >= 2, "{o:?}");
    let (r, _) = render_effects(
        &project_dir,
        &without,
        &seq_id,
        &tmp.0.join("plain.mp4"),
        1.0,
    )
    .await;
    let plain = frames_of(&r.unwrap().out_file, "rgb24");
    let fx = frames_of(&o.out_file, "rgb24");
    assert_eq!(fx.len(), plain.len());
    for (k, (a, b)) in fx.iter().zip(&plain).enumerate() {
        let (ma, mb) = (block(a, 152, 82), block(b, 152, 82));
        assert!(
            (ma - mb).abs() <= 3.0,
            "frame {k}: middle {ma} with the effect, {mb} without"
        );
    }
    // The corners are darker through the effect.
    assert!(block(&fx[10], 0, 0) + 20.0 < block(&plain[10], 0, 0));

    // The same render again: every chunk is resumed, no span drawn.
    let (r, _) = render_effects(&project_dir, &with, &seq_id, &out, 1.0).await;
    let o2 = r.unwrap();
    assert_eq!(o2.resumed, o2.chunks, "{o2:?}");
    assert_eq!((o2.effects_drawn, o2.effect_pages_opened), (0, 0), "{o2:?}");
}

/// A 180x320 (portrait) grey video of 40 frames at `fps` whose frame N is the level 10 + 6N all over: in a 320x180
/// project it leaves margins, so its span is written with `utvideo` into a `.mkv`, whose timestamps are whole
/// milliseconds.
async fn portrait_level_video(tmp: &TempDir, fps: u32) -> String {
    let out = tmp.0.join(format!("세로 portrait {fps}.mkv"));
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            &format!("color=black:s=180x320:r={fps},format=gray,geq=lum=10+N*6"),
            "-frames:v",
            "40",
            "-c:v",
            "ffv1",
        ],
        &out,
    )
    .await;
    out.to_string_lossy().into_owned()
}

/// A letterboxed clip with a page effect is placed from its `utvideo` span frame for frame, at 24, 30 and 60 fps, and
/// also when read from inside the span by smaller chunks: a span frame is never shown twice nor skipped (Matroska's
/// millisecond timestamps put frame 2 at 30 fps at 67 ms, after the output's 66.667 ms).
#[tokio::test(flavor = "multi_thread")]
async fn letterboxed_effect_spans_land_on_every_frame() {
    prerequisites().await;
    effect_prerequisites();
    for fps in [24u32, 30, 60] {
        let tmp = TempDir::new();
        let video = portrait_level_video(&tmp, fps).await;
        let (project_dir, mut state, seq_id) = vignette_project(&tmp, &video);
        state.project.fps = f64::from(fps);
        let a = state.project.assets.get_mut("g").unwrap();
        a.src_fps = Some(f64::from(fps));
        (a.width, a.height) = (Some(180.0), Some(320.0));
        a.duration_frames = 40;
        let items = &mut state.sequences.get_mut(&seq_id).unwrap().tracks[0].items;
        items.retain(|i| i.id() == "fx");
        for chunk in [1.0, 0.25] {
            let out = tmp.0.join(format!("out {fps} {chunk}.mp4"));
            let (r, _) = render_effects(&project_dir, &state, &seq_id, &out, chunk).await;
            let o = r.unwrap();
            let spans = span_pictures(&project_dir);
            assert!(
                spans
                    .iter()
                    .all(|p| p.extension().is_some_and(|e| e == "mkv")),
                "{spans:?}"
            );
            let frames = frames_of(&o.out_file, "rgb24");
            assert_eq!(frames.len(), 30, "{fps} fps");
            let got: Vec<i64> = frames
                .iter()
                .map(|f| ((block(f, 152, 82) - 10.0) / 6.0).round() as i64)
                .collect();
            let want: Vec<i64> = (0..30).collect();
            assert_eq!(
                got, want,
                "{fps} fps, {chunk} s chunks: source frame shown at each output frame"
            );
        }
    }
}

/// A clip's span drawn by hand: 40 frames of 320x180 at `fps` in `utvideo` (`gbrap`, `.mkv`, millisecond timestamps),
/// frame N the level 10 + 6N all over.
async fn utvideo_span(tmp: &TempDir, fps: u32) -> String {
    let out = tmp.0.join(format!("span 스팬 {fps}.mkv"));
    ffmpeg_make(
        &[
            "-f",
            "lavfi",
            "-i",
            &format!("color=black:s=320x180:r={fps},format=gbrp,geq=r=10+N*6:g=10+N*6:b=10+N*6"),
            "-frames:v",
            "40",
            "-pix_fmt",
            "gbrap",
            "-c:v",
            "utvideo",
        ],
        &out,
    )
    .await;
    out.to_string_lossy().into_owned()
}

/// The graph places a `utvideo` span on the output's frame grid itself: read with no frame-rate conversion after the
/// graph (`-fps_mode passthrough`), every output frame comes once, in order, and is the span frame of its clip frame,
/// at 24, 30 and 60 fps, for a range from the clip's start and one from inside it (the span read after `-ss`). Without
/// that, the overlay also emits frames at the span's millisecond times and only the encoder's frame-rate conversion
/// hides them.
#[tokio::test(flavor = "multi_thread")]
async fn a_utvideo_span_is_placed_on_the_frame_grid_by_the_graph() {
    prerequisites().await;
    for fps in [24u32, 30, 60] {
        let tmp = TempDir::new();
        let video = level_video(&tmp).await;
        let span = utvideo_span(&tmp, fps).await;
        let (_, mut state, seq_id) = vignette_project(&tmp, &video);
        state.project.fps = f64::from(fps);
        state.sequences.get_mut(&seq_id).unwrap().tracks[0]
            .items
            .retain(|i| i.id() == "fx");
        for range in [Range { start: 0, end: 30 }, Range { start: 7, end: 30 }] {
            let layers = resolve_timeline(&state, &seq_id, range, "").unwrap();
            let mut effect_files = std::collections::HashMap::new();
            effect_files.insert(
                ovs_render::compose::graph::effect_use(&layers[0]),
                ovs_render::effects::EffectFile {
                    file: span.clone(),
                    first: 0,
                    picture: (320.0, 180.0),
                    clip_start: 0,
                },
            );
            let g = build_graph(
                &layers,
                &GraphOptions {
                    caption_files: Default::default(),
                    fps: f64::from(fps),
                    width: 320.0,
                    height: 180.0,
                    range,
                    use_proxies: false,
                    scene_files: Default::default(),
                    project_width: Some(320.0),
                    project_height: Some(180.0),
                    sample_rate: None,
                    font_file: None,
                    only: Some(ovs_render::compose::graph::Only::Video),
                    alpha_files: Default::default(),
                    speed_files: Default::default(),
                    speed_sounds: Default::default(),
                    effect_files,
                    untagged_hd: Default::default(),
                    ducking: Default::default(),
                    lut_files: Default::default(),
                },
            )
            .unwrap();
            let script = tmp.0.join("filter.txt");
            std::fs::write(&script, &g.filter).unwrap();
            let mut args: Vec<OsString> = vec!["-v".into(), "error".into()];
            args.extend(g.inputs.iter().flatten().map(OsString::from));
            args.extend(
                [
                    "-/filter_complex",
                    &script.to_string_lossy(),
                    "-map",
                    &g.video_out,
                    "-fps_mode",
                    "passthrough",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgb24",
                    "-",
                ]
                .map(OsString::from),
            );
            let out = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
                .args(&args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            let got: Vec<i64> = out
                .stdout
                .chunks(320 * 180 * 3)
                .map(|f| ((block(f, 152, 82) - 10.0) / 6.0).round() as i64)
                .collect();
            let want: Vec<i64> = (range.start..range.end).collect();
            assert_eq!(got, want, "{fps} fps, range {range:?}\n{}", g.filter);
        }
    }
}

/// Renders frames `range` of `b`'s video (`render_timeline` with a range).
async fn render_part(
    b: &Built,
    out_file: &Path,
    chunk_sec: f64,
    (start, end): (i64, i64),
) -> Result<RenderOutput, RenderError> {
    let _permit = RENDERS.acquire().await.unwrap();
    let (mut r, rx) = req(b, out_file, chunk_sec);
    drop(rx);
    r.range = Some(Range { start, end });
    render_timeline(r).await
}

/// A scene whose frame N is N in binary, as [`coded_source`]: six bands down its left quarter, from a quarter of the
/// height to three quarters.
const CODED_SCENE: &str = r#"<!doctype html>
<html><body style="margin:0;background:transparent">
<script>
  const bands = [0, 1, 2, 3, 4, 5].map((b) => {
    const d = document.createElement('div')
    d.style.cssText = `position:absolute;left:0;width:20%;top:${25 + (b * 50) / 6}%;height:${50 / 6}%`
    document.body.append(d)
    return d
  })
  window.__ovs = {
    ready: Promise.resolve(),
    durationInFrames: 128,
    seek: async (f) => bands.forEach((d, b) => { d.style.background = f & (1 << b) ? '#ebebeb' : '#282828' }),
    setProps: async () => {},
  }
</script>
</body></html>
"#;

/// A part of a video shows, frame for frame, what the whole shows there, from its first frame to its last: a clip and
/// a scene that both began before it, a caption that ends inside it and one that begins on its last frame, and sound.
/// 64 frames in chunks of one second, so it is joined from three.
#[tokio::test(flavor = "multi_thread")]
async fn a_range_has_the_picture_captions_and_sound_of_its_part() {
    prerequisites().await;
    let tmp = TempDir::new();
    let src = coded_source_at(&tmp, "원본 coded.mkv", 128, "30").await;
    // Bursts at 1.0 s and 2.5 s of the source.
    let two = "if(between(t,1,1.01)+between(t,2.5,2.51),0.9*sin(2*PI*1000*t),0)";
    let click = sound_source(&tmp, "딸깍 click.wav", two, 3, false).await;
    let (from, to) = (37, 101);
    let mut b = sound_built(tmp, vec![sound_asset("c", &click, 3)], vec![]);
    b.state
        .project
        .assets
        .insert("src".into(), asset("src", &src, AssetKind::Video, 128));
    let scene = b.project_dir.join("scenes").join("coded.html");
    std::fs::create_dir_all(scene.parent().unwrap()).unwrap();
    std::fs::write(&scene, CODED_SCENE).unwrap();
    let Item::Clip(mut under) = clip("under", 10, "src", 125) else {
        unreachable!()
    };
    under.r#in = 5;
    let above = Item::Scene(SceneItem {
        id: "above".into(),
        start: 20,
        version: 1,
        src: "scenes/coded.html".into(),
        r#in: 3,
        duration: 100,
        props: Map::new(),
        transform: DEFAULT_TRANSFORM,
        transition: None,
        fade_in: None,
        fade_out: None,
        shapes: None,
    });
    let caption = |id: &str, start: i64, duration: i64| {
        Item::Caption(CaptionItem {
            id: id.into(),
            start,
            version: 1,
            duration,
            text: "가".into(),
            style: "default".into(),
            look: None,
        })
    };
    let mut captions = video_track("cap", vec![caption("k1", 30, 60), caption("k2", 100, 20)]);
    captions.kind = TrackKind::Caption;
    // The sound begins at frame 30: its bursts are at 2.0 s and 3.5 s of the video, the second one after the part.
    b.seq_mut().tracks = vec![
        video_track("v1", vec![Item::Clip(half(under))]),
        video_track("v2", vec![above]),
        audio_track("a1", vec![clip("sound", 30, "c", 90)]),
        captions,
    ];
    let out = b.root().join("part.mp4");
    let r = render_part(&b, &out, 1.0, (from, to)).await.unwrap();
    assert_eq!(r.chunks, 3);

    let raw = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(&out)
        .args(["-vf", "scale=320:180", "-f", "rawvideo", "-pix_fmt", "gray"])
        .arg("-")
        .output()
        .unwrap()
        .stdout;
    let frames: Vec<&[u8]> = raw.chunks(320 * 180).collect();
    assert_eq!(frames.len() as i64, to - from);
    let code = |x: (usize, usize)| -> Vec<i64> {
        frames
            .iter()
            .map(|f| coded(f, x, (45, 135)).unwrap_or(-1))
            .collect()
    };
    let want = |first: i64| -> Vec<i64> { (from..to).map(|t| (t - first) % 64).collect() };
    // Beside the caption, whose letters are as high as the lowest bit.
    assert_eq!(code((84, 130)), want(5), "the clip's frames");
    assert_eq!(code((8, 56)), want(17), "the scene's frames");
    let shown: Vec<bool> = frames
        .iter()
        .map(|f| f[140 * 320..].iter().filter(|&&p| p > 200).count() > 20)
        .collect();
    let captioned: Vec<bool> = (from..to).map(|t| !(90..100).contains(&t)).collect();
    assert_eq!(shown, captioned, "the captions");

    // The sound: the burst of 2.0 s where the part shows that time, nothing of the one after it, and its length.
    let joined = b.render_dir().join("audio-joined.wav");
    let wav = std::process::Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(&joined)
        .args(["-ac", "1", "-ar", "48000", "-f", "f32le", "-"])
        .output()
        .unwrap()
        .stdout;
    let s: Vec<f32> = wav
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let len = (to - from) as f64 / 30.0;
    assert!(
        (s.len() as f64 / 48000.0 - len).abs() < 0.001,
        "{}",
        s.len()
    );
    let (first, last, _) = burst_in(&s, (0.0, len));
    let at = 2.0 - from as f64 / 30.0;
    assert!((first - at).abs() < 0.002, "{first}, not {at}");
    assert!((last - at - 0.01).abs() < 0.002, "{last}: only one burst");
    let p = ovs_media::probe(&out).await.unwrap();
    assert!((p.duration_sec - len).abs() < 0.05, "{}", p.duration_sec);
}

/// A part and the whole keep their own finished chunks, also when both are rendered to one file name, and a part takes
/// a scene the whole render drew from the cache.
#[tokio::test(flavor = "multi_thread")]
async fn a_range_and_the_whole_keep_their_own_chunks() {
    prerequisites().await;
    let mut b = build(BuildOpts {
        clips: 1,
        ..Default::default()
    });
    add_scenes(&mut b, &[30]);
    let out = b.root().join("out.mp4");
    let whole = render(&b, &out, 2.0).await.unwrap();
    assert_eq!((whole.chunks, whole.resumed), (3, 0));
    assert_eq!(whole.scenes_drawn, 1);
    // Up to the middle of the scene.
    let part = render_part(&b, &out, 1.0, (15, 45)).await.unwrap();
    assert_eq!((part.chunks, part.resumed), (1, 0));
    assert_eq!((part.scenes_drawn, part.scenes_cached), (0, 1));
    assert!(!part.browser_launched);
    let again = render(&b, &out, 2.0).await.unwrap();
    assert_eq!((again.chunks, again.resumed), (3, 3));
    let again = render_part(&b, &out, 1.0, (15, 45)).await.unwrap();
    assert_eq!((again.chunks, again.resumed), (1, 1));
    // The whole length as a range is the whole.
    let all = render_part(&b, &out, 2.0, (0, 150)).await.unwrap();
    assert_eq!((all.chunks, all.resumed), (3, 3));
}

/// A part draws only as much of a scene as it shows, when the cache does not hold the whole scene.
#[tokio::test(flavor = "multi_thread")]
async fn a_range_draws_a_scene_only_as_far_as_it_shows() {
    prerequisites().await;
    let mut b = build(BuildOpts::default());
    add_scenes(&mut b, &[0]);
    let out = b.root().join("out.mp4");
    let r = render_part(&b, &out, 1.0, (4, 9)).await.unwrap();
    assert_eq!(r.scenes_drawn, 1);
    let scenes = b.project_dir.join("cache").join("scenes");
    let mov: Vec<PathBuf> = std::fs::read_dir(scenes)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "mov"))
        .collect();
    assert_eq!(mov.len(), 1);
    assert_eq!(ovs_media::frame_count(&mov[0]).await.unwrap(), 9);
}

/// A range past the end stops at the end; one that holds nothing of the video is refused; and only what the part uses
/// has to be there.
#[tokio::test(flavor = "multi_thread")]
async fn a_range_is_checked_against_the_video() {
    prerequisites().await;
    let mut b = build(BuildOpts {
        clips: 1,
        ..Default::default()
    });
    let r = render_part(&b, &b.root().join("end.mp4"), 1.0, (140, 900))
        .await
        .unwrap();
    assert!((duration(&r.out_file).await - 10.0 / 30.0).abs() < 0.05);
    for bad in [(150, 160), (20, 20), (30, 20), (-5, 20)] {
        let e = render_part(&b, &b.root().join("bad.mp4"), 1.0, bad)
            .await
            .unwrap_err();
        assert!(matches!(e, RenderError::BadRequest(_)), "{bad:?}: {e:?}");
    }
    b.state.project.assets.insert(
        "gone".into(),
        asset("gone", "media/gone.mp4", AssetKind::Video, 30),
    );
    b.seq_mut().tracks[0].items.push(clip("g", 150, "gone", 30));
    let ok = render_part(&b, &b.root().join("before.mp4"), 1.0, (140, 150)).await;
    assert!(ok.is_ok(), "{ok:?}");
    let e = render_part(&b, &b.root().join("with.mp4"), 1.0, (140, 151)).await;
    assert!(matches!(e, Err(RenderError::Preflight { .. })), "{e:?}");
}

/// A part of a clip with page effects reads its span from inside the one the whole render drew.
#[tokio::test(flavor = "multi_thread")]
async fn a_range_reads_the_effect_spans_of_the_whole() {
    prerequisites().await;
    effect_prerequisites();
    let tmp = TempDir::new();
    let video = level_video(&tmp).await;
    let (project_dir, state, seq_id) = vignette_project(&tmp, &video);
    let whole = tmp.0.join("whole.mp4");
    let (r, _) = render_effects(&project_dir, &state, &seq_id, &whole, 1.0).await;
    r.unwrap();
    let b = Built {
        tmp: TempDir(tmp.0.join("unused")),
        project_dir,
        state,
        seq_id,
    };
    let part = tmp.0.join("part.mp4");
    let o = render_part_high(&b, &part, (10, 40)).await;
    assert_eq!((o.effects_drawn, o.effects_cached), (0, 1), "{o:?}");
    let (w, p) = (grey_frames(&whole).await, grey_frames(&part).await);
    assert_eq!(p.len(), 30);
    for (k, f) in p.iter().enumerate() {
        let off = |n: usize| -> f64 {
            let d = f.iter().zip(&w[n]).map(|(a, b)| a.abs_diff(*b) as f64);
            d.sum::<f64>() / f.len() as f64
        };
        assert!(off(10 + k) < 1.0, "frame {k}: {}", off(10 + k));
    }
}

/// As [`render_effects`] renders (180 lines, high quality), for frames `range`.
async fn render_part_high(b: &Built, out: &Path, (start, end): (i64, i64)) -> RenderOutput {
    let _permit = RENDERS.acquire().await.unwrap();
    let (mut r, rx) = req(b, out, 1.0);
    drop(rx);
    r.preset = ovs_render::sized(
        preset("preview").unwrap(),
        Some(180),
        320,
        180,
        ovs_render::Quality::High,
    );
    r.range = Some(Range { start, end });
    render_timeline(r).await.unwrap()
}

#[test]
fn the_name_of_a_part_says_which_part() {
    let name = |file: &str, a: i64, b: i64| {
        part_file(Path::new(file), Range { start: a, end: b }, 30.0)
            .to_string_lossy()
            .replace('\\', "/")
    };
    assert_eq!(name("C:/v/a.b.mp4", 0, 45), "C:/v/a.b-part-0s-1.5s.mp4");
    assert_eq!(
        name("final.mp4", 1801, 2400),
        "final-part-1m00.03s-1m20s.mp4"
    );
    assert_eq!(name("내 영상", 0, 108_300), "내 영상-part-0s-1h00m10s");
    // A name that says it already stays.
    assert_eq!(name("a-part-0s-1.5s.mp4", 0, 45), "a-part-0s-1.5s.mp4");
}

// --- Adjustment clips, chroma key and drawn masks (pro editor, stage 5): the real render ------------------------

fn item(v: serde_json::Value) -> Item {
    serde_json::from_value(v).unwrap()
}

/// Grey pictures under an adjustment clip whose exposure steps down half way, and a grey square over it: its frames
/// only, a value per frame, and nothing of what lies above. Then one that shrinks everything beneath it.
#[tokio::test(flavor = "multi_thread")]
async fn an_adjustment_changes_what_is_beneath_it_in_its_time() {
    prerequisites().await;
    let tmp = TempDir::new();
    let grey = png(&tmp, "grey.png", "color=c=0x808080:s=320x180").await;
    let (mut project, mut sequence) = project_320();
    project.assets.insert("g".into(), image_asset("g", &grey));
    sequence.tracks[0]
        .items
        .push(image_clip("base", 0, "g", 60, |_| {}));
    let adjustments = vec![
        item(
            serde_json::json!({"type": "adjustment", "id": "j", "start": 10, "version": 1, "duration": 20,
            "color": {"exposure": {"keys": [{"f": 0, "v": -1, "ease": "hold"}, {"f": 10, "v": -2}]}}}),
        ),
        item(
            serde_json::json!({"type": "adjustment", "id": "k", "start": 40, "version": 1, "duration": 10,
            "effects": [{"id": "p", "effect": "pushIn", "on": true, "settings": {"at": 0, "length": 10, "strength": 1},
                "channels": {"scale": [{"f": 0, "v": 0.5}]}}]}),
        ),
    ];
    sequence.tracks.insert(1, video_track("tv2", adjustments));
    let above = image_clip("above", 0, "g", 60, |c| {
        c.transform.scale = Keyed::Num(0.25);
        c.transform.x = Keyed::Num(-120.0);
        c.transform.y = Keyed::Num(-60.0);
    });
    sequence.tracks.insert(2, video_track("tv3", vec![above]));
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let out = render_project_size(&tmp, &state, &seq_id, 60).await;
    // A seek shows the first frame at or after its time.
    let at = |f: f64| (f - 0.4) / 30.0;
    for (f, want) in [
        (9.0, 128),
        (10.0, 64),
        (19.0, 64),
        (20.0, 32),
        (29.0, 32),
        (30.0, 128),
    ] {
        let c = pixel_at(&out, at(f), 160, 90).await;
        assert!(close(c, [want; 3], 4), "frame {f}: {c:?}, want {want}");
        let c = pixel_at(&out, at(f), 40, 30).await;
        assert!(close(c, [128; 3], 4), "above it, frame {f}: {c:?}");
    }
    let (mid, edge) = (
        pixel_at(&out, at(45.0), 160, 90).await,
        pixel_at(&out, at(45.0), 300, 160).await,
    );
    assert!(close(mid, [128; 3], 4), "{mid:?}");
    assert!(close(edge, [0; 3], 4), "shrunk: {edge:?}");
}

/// A red square on green over blue: the green goes, the red and what is beneath stay, and a mask cuts the rest.
#[tokio::test(flavor = "multi_thread")]
async fn a_chroma_key_shows_what_is_beneath() {
    prerequisites().await;
    let tmp = TempDir::new();
    let screen = png(
        &tmp,
        "screen.png",
        "color=c=0x1ec832:s=320x180,drawbox=x=110:y=40:w=100:h=100:color=red:t=fill",
    )
    .await;
    let blue = png(&tmp, "blue.png", "color=c=blue:s=320x180").await;
    let (mut project, mut sequence) = project_320();
    project.assets.insert("s".into(), image_asset("s", &screen));
    project.assets.insert("b".into(), image_asset("b", &blue));
    sequence.tracks[0]
        .items
        .push(image_clip("base", 0, "b", 20, |_| {}));
    let chroma = serde_json::json!({"color": "#1ec832", "range": 0.4, "edge": 0.2, "spill": 0.5});
    let keyed = |id: &str, start: i64, shapes: Option<serde_json::Value>| {
        image_clip(id, start, "s", 10, |c| {
            c.chroma = Some(serde_json::from_value(chroma.clone()).unwrap());
            c.shapes = shapes.map(|s| serde_json::from_value(s).unwrap());
        })
    };
    let half =
        serde_json::json!([{"id": "a", "kind": "rect", "x": -80, "y": 0, "w": 160, "h": 180}]);
    sequence.tracks.insert(
        1,
        video_track("tv2", vec![keyed("k", 0, None), keyed("m", 10, Some(half))]),
    );
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let out = render_project_size(&tmp, &state, &seq_id, 20).await;
    for (t, x, want) in [
        (0.17, 40, [0, 0, 255]),
        (0.17, 130, [255, 0, 0]),
        (0.17, 190, [255, 0, 0]),
        (0.5, 40, [0, 0, 255]),
        (0.5, 130, [255, 0, 0]),
        (0.5, 190, [0, 0, 255]),
    ] {
        let c = pixel_at(&out, t, x, 90).await;
        assert!(close(c, want, 12), "{t} s at {x}: {c:?}, want {want:?}");
    }
}

/// White pictures over blue with masks: one that moves, one that is a hole and goes with the clip's own size, and one
/// that keeps an adjustment to a part of the picture.
#[tokio::test(flavor = "multi_thread")]
async fn drawn_masks_keep_what_is_in_them() {
    prerequisites().await;
    let tmp = TempDir::new();
    let white = png(&tmp, "white.png", "color=c=white:s=320x180").await;
    let blue = png(&tmp, "blue.png", "color=c=blue:s=320x180").await;
    let (mut project, mut sequence) = project_320();
    project.assets.insert("w".into(), image_asset("w", &white));
    project.assets.insert("b".into(), image_asset("b", &blue));
    sequence.tracks[0]
        .items
        .push(image_clip("base", 0, "b", 40, |_| {}));
    let shapes = |v: serde_json::Value| Some(serde_json::from_value(v).unwrap());
    sequence.tracks.insert(
        1,
        video_track(
            "tv2",
            vec![
                image_clip("moves", 0, "w", 20, |c| {
                    c.shapes = shapes(
                        serde_json::json!([{"id": "a", "kind": "rect", "y": 0, "w": 100, "h": 100,
                        "x": {"keys": [{"f": 0, "v": 0}, {"f": 10, "v": 100}]}}]),
                    );
                }),
                image_clip("hole", 20, "w", 10, |c| {
                    c.transform.scale = Keyed::Num(0.5);
                    c.transform.x = Keyed::Num(40.0);
                    c.shapes = shapes(
                        serde_json::json!([{"id": "a", "kind": "ellipse", "invert": true,
                        "x": 0, "y": 0, "w": 100, "h": 100}]),
                    );
                }),
                image_clip("whole", 30, "w", 10, |_| {}),
            ],
        ),
    );
    sequence.tracks.insert(
        2,
        video_track(
            "tv3",
            vec![item(serde_json::json!({"type": "adjustment", "id": "j", "start": 30, "version": 1, "duration": 10,
                "color": {"exposure": -1}, "shapes": [{"id": "a", "kind": "rect", "x": -80, "y": 0, "w": 160, "h": 180}]}))],
        ),
    );
    let seq_id = sequence.id.clone();
    let state = State::new(project, vec![sequence]);
    let out = render_project_size(&tmp, &state, &seq_id, 40).await;
    let (w, b) = ([255u8; 3], [0u8, 0, 255]);
    for (f, x, want) in [
        // 100 wide about 160, then about 210, then 260.
        (0, 120, w),
        (0, 225, b),
        (5, 150, b),
        (5, 170, w),
        (5, 250, w),
        (12, 205, b),
        (12, 300, w),
        // The clip at half size about 200: 160 wide, its hole 50 across.
        (25, 100, b),
        (25, 130, w),
        (25, 200, b),
        (25, 180, b),
        (25, 170, w),
        (35, 80, [128; 3]),
        (35, 240, w),
    ] {
        let c = pixel_at(&out, (f as f64 + 0.4) / 30.0, x, 90).await;
        assert!(close(c, want, 8), "frame {f} at {x}: {c:?}, want {want:?}");
    }
}
