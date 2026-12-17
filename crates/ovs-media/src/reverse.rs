//! A clip's frames played backwards, written to a file. ffmpeg's `reverse` holds every frame it reverses in memory,
//! so the range is read one piece (a second by default) at a time: each piece reversed on its own, the pieces joined
//! last first. Memory holds one piece whatever the recording's length, and only the range is read. See "Clip speed"
//! in the stage 2 spec and plan, in Open-VFX-Studio-dev (2026-12-17-effects-keyframes-speed-design,
//! 2026-12-17-clip-speed).
use crate::bin::{ffmpeg_path, os, run};
use crate::encoders::H264_CANDIDATES;
use crate::proxy::alpha_decoder_args;
use crate::{CancellationToken, MediaError, ProgressFn, Result, RunOpts, js_num, with_temp_output};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// How [`reverse_range`] reads and writes.
pub struct ReverseOpts {
    /// The frame rate the range is counted in (the project's); the source is read through `fps` at it.
    pub fps: f64,
    /// The picture's height (width follows, even); `None` keeps the source's size.
    pub height: Option<u32>,
    /// `utvideo` (lossless, the default), `ffv1`, or one of [`H264_CANDIDATES`]. Never libx264/libx265.
    pub encoder: Option<String>,
    /// Arguments after `-c:v <encoder>`: the render's intermediate passes NVENC's high quality (`-cq 16`), the
    /// preview's reversed proxy [`crate::proxy_encoder_args`] without its `-c:v` pair.
    pub quality_args: Vec<String>,
    /// Keep the picture's transparency (`gbrap`; utvideo or ffv1 only).
    pub alpha: bool,
    /// Frames per piece; default `round(fps)` (one second).
    pub piece_frames: Option<u32>,
    pub cancel: Option<CancellationToken>,
    /// Called with 0..1 once per finished piece.
    pub on_progress: Option<ProgressFn>,
}

impl ReverseOpts {
    pub fn new(fps: f64) -> Self {
        Self {
            fps,
            height: None,
            encoder: None,
            quality_args: vec![],
            alpha: false,
            piece_frames: None,
            cancel: None,
            on_progress: None,
        }
    }
}

const LOSSLESS: [&str; 2] = ["utvideo", "ffv1"];

/// Removes the pieces' folder however [`reverse_range`] ends (done, failed or dropped).
struct DirGuard(PathBuf);

impl Drop for DirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A path for the concat demuxer's list: single-quoted, a `'` inside written `'\''`.
fn concat_quote(p: &str) -> String {
    format!("'{}'", p.replace('\'', r"'\''"))
}

/// Writes frames `[from_frame, from_frame + frames)` of `src` (counted at `opts.fps`) to `dest`, last first, without
/// sound. Pieces go to a temporary folder beside `dest`, are joined with the concat demuxer, and `dest` appears only
/// when it is whole ([`with_temp_output`]).
pub async fn reverse_range(
    src: &Path,
    from_frame: i64,
    frames: i64,
    dest: &Path,
    mut opts: ReverseOpts,
) -> Result<()> {
    let encoder = opts.encoder.clone().unwrap_or_else(|| "utvideo".into());
    let lossless = LOSSLESS.contains(&encoder.as_str());
    if !lossless && !H264_CANDIDATES.contains(&encoder.as_str()) {
        return Err(MediaError::EncoderNotAllowed(encoder));
    }
    if opts.alpha && !lossless {
        return Err(MediaError::Invalid(format!(
            "{encoder} cannot keep transparency; use utvideo or ffv1"
        )));
    }
    if from_frame < 0 || frames < 1 {
        return Err(MediaError::Invalid(format!(
            "a reversed range needs a first frame of 0 or more and at least one frame, not {from_frame} and {frames}"
        )));
    }
    if !(opts.fps.is_finite() && opts.fps > 0.0) {
        return Err(MediaError::Invalid(format!(
            "fps must be above 0, not {}",
            opts.fps
        )));
    }
    let piece = opts
        .piece_frames
        .map(i64::from)
        .unwrap_or_else(|| opts.fps.round() as i64)
        .max(1);
    let parent = dest.parent().unwrap_or(Path::new("."));
    tokio::fs::create_dir_all(parent).await?;
    let work = parent.join(format!(
        ".reverse-{}-{:08x}",
        std::process::id(),
        fastrand::u32(..)
    ));
    tokio::fs::create_dir_all(&work).await?;
    let _guard = DirGuard(work.clone());
    let ext = dest
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_else(|| "mkv".into());
    let ffmpeg = ffmpeg_path()?;
    let count = (frames + piece - 1) / piece;
    let mut list = String::from("ffconcat version 1.0\n");
    // Piece j holds the j-th second from the range's end: its frames, reversed, come j-th in the file.
    for j in 0..count {
        let end = from_frame + frames - j * piece;
        let start = (end - piece).max(from_frame);
        let n = end - start;
        let name = format!("piece-{j:05}.{ext}");
        let args = piece_args(src, &encoder, &opts, start, n, &work.join(&name));
        run(
            &ffmpeg,
            &args,
            RunOpts {
                cancel: opts.cancel.clone(),
                ..RunOpts::default()
            },
        )
        .await?;
        list.push_str(&format!(
            "file {}\nduration {}\n",
            concat_quote(&name),
            js_num(n as f64 / opts.fps)
        ));
        if let Some(f) = opts.on_progress.as_mut() {
            f((j + 1) as f64 / count as f64);
        }
    }
    let list_file = work.join("pieces.txt");
    tokio::fs::write(&list_file, list).await?;
    let mut args: Vec<OsString> = [
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "concat",
        "-safe",
        "0",
        "-i",
    ]
    .map(os)
    .into();
    args.push(list_file.into_os_string());
    args.extend(["-map", "0:v:0", "-c", "copy"].map(os));
    if ext.eq_ignore_ascii_case("mp4") || ext.eq_ignore_ascii_case("mov") {
        args.extend(["-movflags", "+faststart"].map(os));
    }
    let cancel = opts.cancel.clone();
    with_temp_output(dest, |tmp| async move {
        args.push(tmp.into_os_string());
        run(
            &ffmpeg,
            &args,
            RunOpts {
                cancel,
                ..RunOpts::default()
            },
        )
        .await
        .map(|_| ())
    })
    .await
}

/// One piece: `n` frames from `start`, read through `fps` (as the render reads a clip), padded with its last frame if
/// the source ends early (so every later frame keeps its place), reversed.
fn piece_args(
    src: &Path,
    encoder: &str,
    opts: &ReverseOpts,
    start: i64,
    n: i64,
    out: &Path,
) -> Vec<OsString> {
    let fps = opts.fps;
    let mut args: Vec<OsString> = ["-y", "-hide_banner", "-loglevel", "error"].map(os).into();
    if opts.alpha {
        args.extend(alpha_decoder_args(src));
    }
    // Two frames past the piece, as the render reads a clip: a variable-frame-rate recording read for exactly the
    // piece's length can end a hair before its last frame.
    args.extend([
        os("-ss"),
        os(js_num(start as f64 / fps)),
        os("-t"),
        os(js_num((n + 2) as f64 / fps)),
        os("-i"),
        src.as_os_str().to_owned(),
        os("-map"),
        os("0:v:0"),
        os("-an"),
        os("-sn"),
        os("-dn"),
        os("-vf"),
    ]);
    let mut vf = vec![format!("fps={}", js_num(fps))];
    if let Some(h) = opts.height {
        vf.push(format!("scale=-2:{h}"));
    }
    vf.push(format!(
        "format={}",
        if opts.alpha { "gbrap" } else { "yuv420p" }
    ));
    vf.push(format!("tpad=stop_mode=clone:stop={n}"));
    vf.push(format!("trim=end_frame={n}"));
    vf.push("reverse".into());
    args.push(os(vf.join(",")));
    args.extend([os("-frames:v"), os(n.to_string()), os("-c:v"), os(encoder)]);
    args.extend(opts.quality_args.iter().map(os));
    args.push(out.as_os_str().to_owned());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concat_paths_quote_their_apostrophes() {
        assert_eq!(concat_quote("piece-00001.mkv"), "'piece-00001.mkv'");
        assert_eq!(concat_quote("it's.mkv"), r"'it'\''s.mkv'");
    }

    #[test]
    fn a_piece_reads_only_its_frames_and_reverses_them() {
        let mut o = ReverseOpts::new(30.0);
        o.height = Some(540);
        o.quality_args = vec!["-cq".into(), "16".into()];
        let a = piece_args(
            Path::new("원본 클립.mp4"),
            "h264_nvenc",
            &o,
            34,
            7,
            Path::new("p.mp4"),
        );
        let s: Vec<String> = a.iter().map(|x| x.to_string_lossy().into_owned()).collect();
        let s = s.join(" ");
        assert!(
            s.contains("-ss 1.1333333333333333 -t 0.3 -i 원본 클립.mp4"),
            "{s}"
        );
        assert!(
            s.contains("-vf fps=30,scale=-2:540,format=yuv420p,tpad=stop_mode=clone:stop=7,trim=end_frame=7,reverse -frames:v 7 -c:v h264_nvenc -cq 16 p.mp4"),
            "{s}"
        );
    }
}
