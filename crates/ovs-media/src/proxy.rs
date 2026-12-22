use crate::bin::{ffmpeg_path, os, run};
use crate::encoders::{detect_encoders, h264_encoder, proxy_encoder_args};
use crate::hwdecode::{Decode, cuda_if, with_cpu_fallback};
use crate::probe::{Probe, probe};
use crate::{CancellationToken, ProgressFn, Result, RunOpts, js_num, with_temp_output};
use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Opus sound for a `.webm` the preview plays: FFmpeg's own encoder (the ffmpeg OVS ships has no libopus), which FFmpeg
/// calls experimental and which takes one or two channels.
pub const OPUS_ARGS: [&str; 8] = [
    "-c:a",
    "opus",
    "-strict",
    "experimental",
    "-ac",
    "2",
    "-b:a",
    "128k",
];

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

/// What a proxy file is: `webm` (VP9) for a picture with transparency, and for every one on a computer where nothing
/// makes H.264 (Windows N and KN without Media Foundation and without a graphics card that can); else `mp4`.
pub async fn proxy_ext(alpha: bool) -> &'static str {
    if alpha || detect_encoders().await.is_ok_and(|e| e.h264.is_empty()) {
        "webm"
    } else {
        "mp4"
    }
}

/// Preview proxy: constant frame rate at the project fps, short GOP (-g 15) for scrubbing, AAC 128k.
/// A `.webm` destination is VP9 with Opus sound: it keeps transparency (`yuva420p`), and serves where nothing makes H.264
/// ([`proxy_ext`]).
/// With NVENC the source is also decoded and scaled on the GPU ([`proxy_decode`]); when that fails the proxy is
/// made again on the CPU.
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
        None => h264_encoder().await?,
    };
    let info = probe(src).await?;
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let ffmpeg = ffmpeg_path()?;
    // Both attempts report to the one progress callback (a CPU retry starts again from 0).
    let progress = opts.on_progress.map(|f| Arc::new(Mutex::new(f)));
    let attempt = |decode| {
        let args = proxy_args(src, &encoder, opts.fps, height, &info, decode);
        let run_opts = RunOpts {
            on_progress: progress.clone().map(shared_progress),
            duration_sec: Some(info.duration_sec),
            cancel: opts.cancel.clone(),
        };
        let ffmpeg = &ffmpeg;
        async move {
            let mut args = args?;
            with_temp_output(dest, |tmp| async move {
                args.push(tmp.into_os_string());
                run(ffmpeg, &args, run_opts).await.map(|_| ())
            })
            .await
        }
    };
    with_cpu_fallback(proxy_decode(&encoder, &info), attempt)
        .await
        .map(|_| ())
}

fn shared_progress(f: Arc<Mutex<ProgressFn>>) -> ProgressFn {
    Box::new(move |frac| {
        if let Ok(mut f) = f.lock() {
            f(frac);
        }
    })
}

/// GPU decode and scale only next to NVENC: an NVIDIA card, where NVDEC sits beside the encoder. QSV and AMF
/// machines keep the CPU path (GPU support covers NVIDIA; see [`cuda_if`] for rotated sources).
pub(crate) fn proxy_decode(encoder: &str, info: &Probe) -> Decode {
    cuda_if(encoder == "h264_nvenc", info)
}

/// The width of the `height` high proxy of a source (16:9 when its size is unknown).
fn proxy_width(info: &Probe, height: u32) -> u32 {
    let (w, h) = (info.width.unwrap_or(16), info.height.unwrap_or(9));
    (f64::from(height) * f64::from(w) / f64::from(h.max(1))).round() as u32
}

/// The ffmpeg arguments of a proxy, all but the output file.
pub(crate) fn proxy_args(
    src: &Path,
    encoder: &str,
    fps: f64,
    height: u32,
    info: &Probe,
    decode: Decode,
) -> Result<Vec<OsString>> {
    let has_audio = info.has_audio;
    let mut args: Vec<OsString> = ["-y", "-hide_banner"].map(os).into();
    args.extend(decode.input_args().iter().copied().map(os));
    args.extend([
        os("-i"),
        src.as_os_str().to_owned(),
        os("-map"),
        os("0:v:0"),
        os("-vf"),
    ]);
    let fps = js_num(fps);
    args.push(os(match decode {
        Decode::Cpu => format!("fps={fps},scale=-2:{height}"),
        // fps first: a 60 fps source for a 30 fps project scales only the frames it keeps (scaling first was
        // four times slower on a 4K 60 fps recording). nv12 is 8-bit 4:2:0, what NVENC takes for yuv420p H.264.
        Decode::Cuda => format!("fps={fps},scale_cuda=-2:{height}:format=nv12"),
    }));
    let width = proxy_width(info, height);
    args.extend(
        proxy_encoder_args(encoder, width, height)?
            .into_iter()
            .map(os),
    );
    args.extend(["-g", "15"].map(os));
    if decode == Decode::Cpu {
        // CUDA frames go to NVENC as they are; a software pixel format would need a download first.
        args.extend(["-pix_fmt", "yuv420p"].map(os));
    }
    if has_audio {
        args.extend(["-map", "0:a:0", "-c:a", "aac", "-b:a", "128k"].map(os));
    } else {
        args.push(os("-an"));
    }
    args.extend(["-movflags", "+faststart"].map(os));
    Ok(args)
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
    if info.alpha {
        args.extend(alpha_decoder_args(src));
    }
    args.extend([
        os("-i"),
        src.as_os_str().to_owned(),
        os("-map"),
        os("0:v:0"),
    ]);
    let pix_fmt = if info.alpha { "yuva420p" } else { "yuv420p" };
    args.push(os("-vf"));
    args.push(os(format!(
        "fps={},scale=-2:{height},format={pix_fmt}",
        js_num(opts.fps)
    )));
    args.extend(
        [
            "-c:v",
            "libvpx-vp9",
            "-pix_fmt",
            pix_fmt,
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
        args.extend(["-map", "0:a:0"].map(os));
        args.extend(OPUS_ARGS.map(os));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::parse_probe;

    fn joined(a: &[OsString]) -> String {
        a.iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn video(extra: &str) -> Probe {
        parse_probe(&format!(r#"{{"streams":[{{"codec_type":"video","codec_name":"h264","r_frame_rate":"60/1","avg_frame_rate":"60/1","width":3840,"height":2160{extra}}}],"format":{{"duration":"1"}}}}"#)).unwrap()
    }

    /// A 4K source, with or without sound.
    fn source(has_audio: bool) -> Probe {
        Probe {
            has_audio,
            ..video("")
        }
    }

    /// Windows' own encoder: a bit rate for the proxy's size (the source is 4K), a keyframe every 15 frames, 4:2:0.
    #[test]
    fn without_a_card_the_proxy_is_made_by_windows_encoder() {
        let args = |height| {
            let src = Path::new("in.mp4");
            joined(&proxy_args(src, "h264_mf", 30.0, height, &source(true), Decode::Cpu).unwrap())
        };
        let s = args(1080);
        assert!(
            s.contains("-c:v h264_mf -b:v 8000k -g 15 -pix_fmt yuv420p"),
            "{s}"
        );
        assert!(args(540).contains("-b:v 2000k"));
    }

    #[test]
    fn nvenc_decodes_and_scales_on_the_gpu() {
        let a = proxy_args(
            Path::new("in.mp4"),
            "h264_nvenc",
            30.0,
            540,
            &source(true),
            Decode::Cuda,
        )
        .unwrap();
        let s = joined(&a);
        assert!(
            s.starts_with("-y -hide_banner -hwaccel cuda -hwaccel_output_format cuda -i in.mp4"),
            "{s}"
        );
        assert!(
            s.contains("-vf fps=30,scale_cuda=-2:540:format=nv12 "),
            "{s}"
        );
        assert!(s.contains("-c:v h264_nvenc"), "{s}");
        assert!(
            !s.contains("-pix_fmt"),
            "CUDA frames go to NVENC as they are: {s}"
        );
        assert!(s.contains("-map 0:a:0 -c:a aac"), "{s}");
    }

    #[test]
    fn the_cpu_path_decodes_and_scales_in_software() {
        let a = proxy_args(
            Path::new("in.mp4"),
            "h264_nvenc",
            30.0,
            540,
            &source(false),
            Decode::Cpu,
        )
        .unwrap();
        let s = joined(&a);
        assert!(s.starts_with("-y -hide_banner -i in.mp4"), "{s}");
        assert!(s.contains("-vf fps=30,scale=-2:540 "), "{s}");
        assert!(s.contains("-pix_fmt yuv420p"), "{s}");
        assert!(s.contains("-an"), "{s}");
        assert!(!s.contains("cuda"), "{s}");
    }

    #[test]
    fn gpu_decode_only_with_nvenc_and_an_upright_picture() {
        let upright = video("");
        let rotated = video(r#","side_data_list":[{"rotation":90}]"#);
        assert_eq!(proxy_decode("h264_nvenc", &upright), Decode::Cuda);
        assert_eq!(proxy_decode("h264_nvenc", &rotated), Decode::Cpu);
        for enc in ["h264_qsv", "h264_amf", "h264_mf", "libopenh264"] {
            assert_eq!(proxy_decode(enc, &upright), Decode::Cpu, "{enc}");
        }
    }
}
