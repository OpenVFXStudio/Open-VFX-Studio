use crate::bin::{ffmpeg_path, os, run};
use crate::encoders::{detect_encoders, proxy_encoder_args};
use crate::probe::probe;
use crate::{CancellationToken, MediaError, ProgressFn, Result, RunOpts, js_num, with_temp_output};
use std::ffi::OsString;
use std::path::Path;

pub struct ProxyOpts {
    pub fps: f64,
    /// Default 540.
    pub height: Option<u32>,
    pub encoder: Option<String>,
    pub cancel: Option<CancellationToken>,
    pub on_progress: Option<ProgressFn>,
}

impl ProxyOpts {
    pub fn new(fps: f64) -> Self {
        Self {
            fps,
            height: None,
            encoder: None,
            cancel: None,
            on_progress: None,
        }
    }
}

/// Preview proxy: constant frame rate at the project fps, short GOP (-g 15) for scrubbing, AAC 128k.
/// A `.webm` destination keeps transparency: VP9 with alpha (`yuva420p`) and Opus sound.
pub async fn make_proxy(src: &Path, dest: &Path, opts: ProxyOpts) -> Result<()> {
    if dest
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("webm"))
    {
        return make_alpha_proxy(src, dest, opts).await;
    }
    let height = opts.height.unwrap_or(540);
    let encoder = match opts.encoder {
        Some(e) => e,
        None => detect_encoders().await?.h264,
    };
    if encoder.is_empty() {
        return Err(MediaError::NoEncoder);
    }
    let info = probe(src).await?;
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let mut args: Vec<OsString> = vec![
        os("-y"),
        os("-hide_banner"),
        os("-i"),
        src.as_os_str().to_owned(),
        os("-map"),
        os("0:v:0"),
        os("-vf"),
        os(format!("fps={},scale=-2:{height}", js_num(opts.fps))),
    ];
    args.extend(proxy_encoder_args(&encoder)?.into_iter().map(os));
    args.extend(["-g", "15", "-pix_fmt", "yuv420p"].map(os));
    if info.has_audio {
        args.extend(["-map", "0:a:0", "-c:a", "aac", "-b:a", "128k"].map(os));
    } else {
        args.push(os("-an"));
    }
    args.extend(["-movflags", "+faststart"].map(os));
    let ffmpeg = ffmpeg_path()?;
    let run_opts = RunOpts {
        on_progress: opts.on_progress,
        duration_sec: Some(info.duration_sec),
        cancel: opts.cancel,
    };
    with_temp_output(dest, |tmp| async move {
        args.push(tmp.into_os_string());
        run(&ffmpeg, &args, run_opts).await.map(|_| ())
    })
    .await
}

/// Arguments that decode a source keeping its alpha: VP9 alpha needs the libvpx decoder.
pub fn alpha_decoder_args(src: &Path) -> Vec<OsString> {
    let webm = src
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("webm") || e.eq_ignore_ascii_case("mkv"));
    if webm {
        vec![os("-c:v"), os("libvpx-vp9")]
    } else {
        vec![]
    }
}

async fn make_alpha_proxy(src: &Path, dest: &Path, opts: ProxyOpts) -> Result<()> {
    let height = opts.height.unwrap_or(540);
    let info = probe(src).await?;
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let mut args: Vec<OsString> = vec![os("-y"), os("-hide_banner")];
    args.extend(alpha_decoder_args(src));
    args.extend([
        os("-i"),
        src.as_os_str().to_owned(),
        os("-map"),
        os("0:v:0"),
    ]);
    args.push(os("-vf"));
    args.push(os(format!(
        "fps={},scale=-2:{height},format=yuva420p",
        js_num(opts.fps)
    )));
    args.extend(
        [
            "-c:v",
            "libvpx-vp9",
            "-pix_fmt",
            "yuva420p",
            "-b:v",
            "0",
            "-crf",
            "34",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-row-mt",
            "1",
            "-g",
            "15",
            "-auto-alt-ref",
            "0",
        ]
        .map(os),
    );
    if info.has_audio {
        args.extend(["-map", "0:a:0", "-c:a", "libopus", "-b:a", "128k"].map(os));
    } else {
        args.push(os("-an"));
    }
    let ffmpeg = ffmpeg_path()?;
    let run_opts = RunOpts {
        on_progress: opts.on_progress,
        duration_sec: Some(info.duration_sec),
        cancel: opts.cancel,
    };
    with_temp_output(dest, |tmp| async move {
        args.push(tmp.into_os_string());
        run(&ffmpeg, &args, run_opts).await.map(|_| ())
    })
    .await
}
