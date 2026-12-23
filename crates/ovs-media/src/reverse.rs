//! A clip's frames played backwards, written to a file. ffmpeg's `reverse` holds every frame it reverses in memory,
//! so the range is read one piece (a second by default) at a time: each piece reversed on its own, the pieces joined
//! last first. Memory holds one piece whatever the recording's length, and only the range is read. See "Clip speed"
//! in the stage 2 spec and plan, in Open-VFX-Studio-dev (2026-12-17-effects-keyframes-speed-design,
//! 2026-12-17-clip-speed).
use crate::bin::{ffmpeg_path, os, run};
use crate::colour::{stream_tags, to_709};
use crate::encoders::H264_CANDIDATES;
use crate::grid::{grid_lead, grid_read_held, last_frame};
use crate::probe::{Probe, probe};
use crate::proxy::alpha_decoder_args;
use crate::stills::{Stills, stills};
use crate::{
    CancellationToken, MediaError, ProgressFn, Result, RunOpts, TempDir, js_num, with_temp_output,
};
use std::ffi::OsString;
use std::path::Path;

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
    /// For the preview to play: BT.709 with every tag set, as its other files. Else the source's own values.
    pub to_play: bool,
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
            to_play: false,
            piece_frames: None,
            cancel: None,
            on_progress: None,
        }
    }
}

const LOSSLESS: [&str; 2] = ["utvideo", "ffv1"];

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
    let info = probe(src).await?;
    let stills = if info.sparse {
        Some(stills(src).await?)
    } else {
        None
    };
    let parent = dest.parent().unwrap_or(Path::new("."));
    tokio::fs::create_dir_all(parent).await?;
    // Removed however this ends (done, failed, cancelled or dropped).
    let tmp = TempDir::new_in(parent, "reverse").await?;
    let work = tmp.path();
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
        let of = (&info, stills.as_deref());
        let args = piece_args(src, &encoder, &opts, of, (start, n), &work.join(&name))?;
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
    (info, stills): (&Probe, Option<&Stills>),
    (start, n): (i64, i64),
    out: &Path,
) -> Result<Vec<OsString>> {
    let fps = opts.fps;
    let mut args: Vec<OsString> = ["-y", "-hide_banner", "-loglevel", "error"].map(os).into();
    if opts.alpha {
        args.extend(alpha_decoder_args(src));
    }
    // Two frames past the piece, as the render reads a clip: a variable-frame-rate recording read for exactly the
    // piece's length can end a hair before its last frame. On the grid from the file's start, as the render reads a
    // clip: pieces of a source at another rate join without a frame shifted at their boundaries.
    // (One that starts after the last picture is that picture.)
    let last = info.pictures_end.map_or(start, |end| last_frame(end, fps));
    let first = start.min(last);
    let lead = stills.map_or(grid_lead(fps), |s| s.lead(first, fps));
    let grid = grid_read_held(first, n + 2, fps, lead);
    args.extend(crate::KEEP_FILTERS.map(os));
    args.extend([
        os("-ss"),
        os(&grid.ss),
        os("-t"),
        os(&grid.t),
        os("-i"),
        src.as_os_str().to_owned(),
        os("-map"),
        os("0:v:0"),
        os("-an"),
        os("-sn"),
        os("-dn"),
        os("-vf"),
    ]);
    let mut vf = grid.filters;
    let size = opts.height.map(|h| format!("-2:{h}"));
    if opts.to_play || (info.hdr.is_some() && !opts.alpha) {
        // HDR becomes BT.709 here, before eight bits are all there is.
        vf.push(to_709(size.as_deref(), info, "yuv420p")?);
    } else if opts.alpha {
        // Kept in RGB: read as the render reads the clip when it runs forwards.
        vf.push(info.colours().read(size.as_deref())?);
        vf.push("format=gbrap".into());
    } else {
        vf.extend(size.map(|s| format!("scale={s}")));
        vf.push("format=yuv420p".into());
    }
    vf.push(format!("trim=end_frame={n}"));
    vf.push("reverse".into());
    // From nought: a Matroska piece of a few frames does not say when it starts, and is then joined that much too late.
    vf.push("setpts=PTS-STARTPTS".into());
    args.push(os(vf.join(",")));
    args.extend([os("-frames:v"), os(n.to_string()), os("-c:v"), os(encoder)]);
    args.extend(opts.quality_args.iter().map(os));
    if opts.to_play {
        args.extend(stream_tags(encoder).into_iter().map(os));
    }
    args.push(out.as_os_str().to_owned());
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concat_paths_quote_their_apostrophes() {
        assert_eq!(concat_quote("piece-00001.mkv"), "'piece-00001.mkv'");
        assert_eq!(concat_quote("it's.mkv"), r"'it'\''s.mkv'");
    }

    /// A clip with transparency is kept in RGB, so its colours are read here, exactly (without a tag as BT.601, whatever
    /// its size: `probe::is_untagged_hd`).
    #[test]
    fn a_piece_with_transparency_is_read_as_the_clip_is_forwards() {
        let mut o = ReverseOpts::new(30.0);
        o.alpha = true;
        let hd = crate::probe::parse_probe(
            r#"{"streams":[{"codec_type":"video","width":1920,"height":1080,"pix_fmt":"yuva420p"}],"format":{}}"#,
        )
        .unwrap();
        let (src, out) = (Path::new("a.webm"), Path::new("p.mkv"));
        let a = piece_args(src, "utvideo", &o, (&hd, None), (0, 7), out).unwrap();
        let read = format!("{},format=gbrap,", crate::READ);
        assert!(
            a.iter().any(|x| x.to_string_lossy().contains(&read)),
            "{a:?}"
        );
    }

    #[test]
    fn a_piece_reads_only_its_frames_on_the_grid_and_reverses_them() {
        // On the grid from the file's start (`crate::grid`): from 8 frames early, the lead dropped.
        let mut o = ReverseOpts::new(30.0);
        o.height = Some(540);
        o.quality_args = vec!["-cq".into(), "16".into()];
        let plain = crate::probe::parse_probe(
            r#"{"streams":[{"codec_type":"video","width":640,"height":360}],"format":{}}"#,
        )
        .unwrap();
        let a = piece_args(
            Path::new("원본 클립.mp4"),
            "h264_nvenc",
            &o,
            (&plain, None),
            (34, 7),
            Path::new("p.mp4"),
        )
        .unwrap();
        let s: Vec<String> = a.iter().map(|x| x.to_string_lossy().into_owned()).collect();
        let s = s.join(" ");
        assert!(
            s.contains("-ss 0.866667 -t 0.566667 -i 원본 클립.mp4"),
            "{s}"
        );
        assert!(
            s.contains("-vf setpts=PTS+round(0.866667/TB),settb=1/30000,fps=30:start_time=0.866667,tpad=stop_mode=clone:stop=17,trim=start_pts=34:end_pts=43,scale=-2:540,format=yuv420p,trim=end_frame=7,reverse,setpts=PTS-STARTPTS -frames:v 7 -c:v h264_nvenc -cq 16 p.mp4"),
            "{s}"
        );
    }
}
