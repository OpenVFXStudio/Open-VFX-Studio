use crate::bin::{ffmpeg_path, os, run};
use crate::encoders::{detect_encoders, proxy_encoder_args};
use crate::hwdecode::{Decode, cuda_if, with_cpu_fallback};
use crate::probe::{Probe, probe};
use crate::{CancellationToken, MediaError, ProgressFn, Result, RunOpts, js_num, with_temp_output};
use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, Mutex};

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
        None => detect_encoders().await?.h264,
    };
    if encoder.is_empty() {
        return Err(MediaError::NoEncoder);
    }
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
            ..Default::default()
        };
        let ffmpeg = &ffmpeg;
        async move {
            let mut args = args?;
            with_temp_output(dest, |tmp| async move {
                args.push(tmp.into_os_string());
                run(ffmpeg, &args, run_opts).await.map(|r| r.stderr)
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
    args.extend(proxy_encoder_args(encoder)?.into_iter().map(os));
    args.extend(["-g", "15"].map(os));
    if decode == Decode::Cpu {
        // CUDA frames go to NVENC as they are; a software pixel format would need a download first.
        args.extend(["-pix_fmt", "yuv420p"].map(os));
    }
    if info.untagged_hd {
        // BT.709 by its size, which the smaller proxy no longer shows: a browser would read it as BT.601.
        args.extend(
            [
                "-bsf:v",
                "h264_metadata=colour_primaries=1:transfer_characteristics=1:matrix_coefficients=1",
            ]
            .map(os),
        );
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
        ..Default::default()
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
            ..video(r#","color_space":"bt709""#)
        }
    }

    #[test]
    fn a_proxy_of_untagged_hd_says_it_is_bt709() {
        for decode in [Decode::Cpu, Decode::Cuda] {
            let args = |info: &Probe| {
                joined(
                    &proxy_args(Path::new("in.mp4"), "h264_nvenc", 30.0, 540, info, decode)
                        .unwrap(),
                )
            };
            let untagged = args(&video(r#","pix_fmt":"yuv420p""#));
            assert!(untagged.contains("-bsf:v h264_metadata=colour_primaries=1:transfer_characteristics=1:matrix_coefficients=1"), "{untagged}");
            let tagged = args(&source(false));
            assert!(!tagged.contains("h264_metadata"), "{tagged}");
        }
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
            s.starts_with("-y -hide_banner -reinit_filter:v 0 -hwaccel cuda -hwaccel_output_format cuda -i in.mp4"),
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
        assert!(
            s.starts_with("-y -hide_banner -reinit_filter:v 0 -i in.mp4"),
            "{s}"
        );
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
        for enc in ["h264_qsv", "h264_amf", "libopenh264"] {
            assert_eq!(proxy_decode(enc, &upright), Decode::Cpu, "{enc}");
        }
    }
}
