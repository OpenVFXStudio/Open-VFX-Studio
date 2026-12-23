//! The file the preview plays a steadied clip from: a stretch of its source, masked as the clip is, its pictures moved by
//! the render's own code ([`super::steady`]), small and with its sound. The studio draws the rest over it (the colour key,
//! the effects, the transform), as over any clip.
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use ovs_media::{TempDir, with_temp_output};
use ovs_project::{Mask, State, Steady};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::pump::{SpanProgress, finished, probe_picture, spawn, stderr_of};
use super::steady::Steadying;
use crate::compose::graph::{GraphOptions, Only, input_args, source_part};
use crate::compose::resolve::{LayerSource, Range, alpha_files, resolve_timeline};
use crate::js::js_num;
use crate::scene::{CancellationToken, RenderError};
use crate::speed_media::bad;

pub struct SteadiedProxy {
    pub project_dir: PathBuf,
    pub state: Arc<State>,
    pub asset: String,
    /// Source frames `[from, to)`.
    pub range: (i64, i64),
    pub steady: Steady,
    pub mask: Option<Mask>,
    /// The picture's height; the width follows.
    pub height: u32,
    /// The H.264 encoder for an `.mp4`; a `.webm` (VP9, which keeps transparency) needs none.
    pub encoder: String,
    pub dest: PathBuf,
    pub cancel: CancellationToken,
    pub progress: Option<SpanProgress>,
}

/// Frames moved at once.
const AT_ONCE: usize = 4;

fn vp9_args() -> Vec<String> {
    "-c:v libvpx-vp9 -b:v 0 -crf 34 -deadline realtime -cpu-used 8 -row-mt 1 -g 15 -auto-alt-ref 0"
        .split(' ')
        .map(String::from)
        .collect()
}

/// Makes the file; a failure or a cancel leaves nothing.
pub async fn steadied_proxy(req: SteadiedProxy) -> Result<(), RenderError> {
    let (from, to) = req.range;
    if to <= from {
        return Err(bad("a steadied preview needs at least one frame"));
    }
    let n = (to - from) as usize;
    let fps = req.state.project.fps;
    // The stretch as a clip of its own, resolved and read as the render reads any clip.
    let clip = json!({
        "id": "steadied", "type": "clip", "start": 0, "version": 1, "asset": req.asset, "in": from, "out": to,
        "volumeDb": 0, "transform": { "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 },
        "steady": req.steady,
    });
    let mut clip = clip;
    if let Some(m) = &req.mask {
        clip["mask"] = json!(m);
    }
    let seq = serde_json::from_value(json!({
        "id": "steadied", "name": "", "markers": [], "comments": [],
        "tracks": [{ "id": "t", "kind": "video", "name": "", "muted": false, "items": [clip] }],
    }))
    .map_err(|e| bad(e.to_string()))?;
    let state = State::new(req.state.project.clone(), vec![seq]);
    let dir = req.project_dir.to_string_lossy().into_owned();
    let range = Range {
        start: 0,
        end: n as i64,
    };
    let layers = resolve_timeline(&state, "steadied", range, &dir)?;
    let layer = (layers.iter())
        .find(|l| l.steady.is_some())
        .ok_or_else(|| bad(format!("{} has no moving picture to steady", req.asset)))?;
    let LayerSource::File { file, proxy, .. } = &layer.source else {
        return Err(bad("only a video can be steadied"));
    };
    let (pw, ph, _) = probe_picture(proxy.as_deref().unwrap_or(file)).await?;
    let h = req.height.max(2) / 2 * 2;
    let w = ((f64::from(h) * f64::from(pw) / f64::from(ph.max(1)) / 2.0).round() as u32 * 2).max(2);
    let report = |f: f64| {
        if let Some(p) = &req.progress {
            p(f);
        }
    };

    let heard = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let hear: ovs_media::track::Progress = {
        let h = heard.clone();
        Arc::new(move |f| h.store((f * 1000.0) as u64, std::sync::atomic::Ordering::Relaxed))
    };
    let find = Steadying::of(
        layer,
        &req.project_dir,
        (0, n as i64),
        fps,
        (f64::from(pw), f64::from(ph)),
        [0, 0, w, h],
        w,
        false,
        &req.cancel,
        Some(hear),
    );
    let done = || heard.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1000.0;
    let steadying = super::steady::watched(find, || report(done() / 3.0))
        .await?
        .ok_or_else(|| bad("the clip is not steadied"))?;
    let before = if done() > 0.0 { 1.0 / 3.0 } else { 0.0 };

    let options = GraphOptions {
        fps,
        width: f64::from(w),
        height: f64::from(h),
        range,
        use_proxies: true,
        scene_files: HashMap::new(),
        project_width: None,
        project_height: None,
        sample_rate: None,
        font_file: None,
        only: Some(Only::Video),
        alpha_files: alpha_files(&state.project, &dir),
        speed_files: HashMap::new(),
        speed_sounds: HashMap::new(),
        effect_files: HashMap::new(),
        readings: crate::compose::matrix::readings([layer], true).await?,
        ducking: Default::default(),
        lut_files: HashMap::new(),
        caption_files: HashMap::new(),
    };
    let sp = source_part(layer, &options, 0, 0, n as i64).map_err(|e| bad(e.to_string()))?;
    let mut chain = sp.chain.clone();
    chain.push(format!("scale=w={w}:h={h}"));
    chain.push("format=rgba".into());
    let mut graph = sp.filters.clone();
    graph.push(format!("[{}]{}[out]", sp.label, chain.join(",")));

    let folder = req.dest.parent().unwrap_or(Path::new(".")).to_path_buf();
    tokio::fs::create_dir_all(&folder).await?;
    let work = TempDir::new_in(&folder, "steady").await?;
    let script = work.path().join("filter.txt");
    tokio::fs::write(&script, graph.join(";")).await?;
    let os = |s: &str| OsString::from(s);
    let count = n.to_string();
    let mut dec: Vec<OsString> = ["-hide_banner", "-v", "error", "-nostdin"].map(os).into();
    dec.extend(input_args(&sp.inputs));
    dec.extend([os("-/filter_complex"), script.into_os_string()]);
    dec.extend(["-map", "[out]", "-an", "-frames:v", &count].map(os));
    dec.extend(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"].map(os));

    let webm = req.dest.extension().is_some_and(|e| e == "webm");
    let sec = |frames: i64| js_num((frames as f64 / fps * 1e6).round() / 1e6);
    let size = format!("{w}x{h}");
    let mut enc: Vec<OsString> = ["-hide_banner", "-v", "error", "-y"].map(os).into();
    enc.extend(["-f", "rawvideo", "-pix_fmt", "rgba", "-video_size", &size].map(os));
    enc.extend(["-framerate", &js_num(fps), "-i", "pipe:0"].map(os));
    enc.extend(["-ss", &sec(from), "-t", &sec(to - from), "-i", file].map(os));
    enc.extend(["-map", "0:v", "-map", "1:a:0?"].map(os));
    let (coder, pix_fmt, sound): (Vec<String>, _, Vec<&str>) = if webm {
        (vp9_args(), "yuva420p", ovs_media::OPUS_ARGS.to_vec())
    } else {
        let mut a = ovs_media::proxy_encoder_args(&req.encoder, w, h)?;
        a.extend(["-g", "15"].map(String::from));
        (a, "yuv420p", vec!["-c:a", "aac", "-b:a", "128k"])
    };
    enc.extend(
        ovs_media::rgb_to_709(&req.encoder, pix_fmt)
            .iter()
            .map(|s| os(s)),
    );
    enc.extend(coder.iter().map(|s| os(s)));
    enc.extend(["-pix_fmt", pix_fmt, "-frames:v", &count].map(os));
    enc.extend(sound.into_iter().map(os));
    if !webm {
        enc.extend(["-movflags", "+faststart"].map(os));
    }

    let ffmpeg = ovs_media::ffmpeg_path()?;
    let bytes = w as usize * h as usize * 4;
    let make = |tmp: PathBuf| {
        let (dec, mut enc, ffmpeg, steadying, report) =
            (&dec, enc.clone(), &ffmpeg, &steadying, &report);
        enc.push(tmp.into_os_string());
        async move {
            let mut dec = spawn(ffmpeg, dec, Stdio::null(), Stdio::piped())?;
            let dec_err = stderr_of(&mut dec);
            let mut enc = spawn(ffmpeg, &enc, Stdio::piped(), Stdio::null())?;
            let enc_err = stderr_of(&mut enc);
            let mut from = dec.stdout.take().expect("the decoder's stdout is piped");
            let mut to = enc.stdin.take().expect("the encoder's stdin is piped");
            let mut at = 0;
            let mut ended = false;
            'all: while at < n {
                let mut batch = vec![];
                while batch.len() < AT_ONCE.min(n - at) {
                    let mut f = vec![0u8; bytes];
                    if ended || from.read_exact(&mut f).await.is_err() {
                        // The file ends before its length says: nothing is shown there.
                        ended = true;
                        f.fill(0);
                    }
                    batch.push(f);
                }
                let moved = batch.into_iter().enumerate().map(|(j, f)| {
                    let s = steadying.clone();
                    tokio::task::spawn_blocking(move || s.frame(at + j, f))
                });
                for f in futures::future::join_all(moved).await {
                    let f = f.map_err(|e| RenderError::Io(std::io::Error::other(e)))?;
                    if to.write_all(&f).await.is_err() {
                        // The encoder says why below.
                        break 'all;
                    }
                    at += 1;
                }
                report((before + (1.0 - before) * at as f64 / n as f64).min(0.99));
            }
            let _ = to.shutdown().await;
            drop((to, from));
            finished(enc, enc_err, "encoding the steadied preview").await?;
            finished(dec, dec_err, "decoding the clip").await
        }
    };
    let made = with_temp_output(&req.dest, make);
    tokio::select! {
        r = made => r,
        () = req.cancel.cancelled() => Err(RenderError::Cancelled),
    }
}
