//! Loudness: a file's (or a clip's span's) EBU R128 integrated loudness and true peak, so clips can be set to one
//! loudness on request (an agent's level_audio: VoxCPM2 lines came out up to 19 dB apart).

use crate::{Result, RunOpts, ffmpeg_path, run};
use std::ffi::OsString;
use std::path::Path;

/// A file's integrated loudness (LUFS; -70 for silence) and true peak (dBTP).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Loudness {
    pub integrated: f64,
    pub true_peak: f64,
}

/// The value on the line after `heading` that starts with `label` (ffmpeg's ebur128 summary).
fn summary_value(stderr: &str, heading: &str, label: &str) -> Option<f64> {
    let rest = &stderr[stderr.rfind(heading)? + heading.len()..];
    let line = rest.lines().find(|l| l.trim_start().starts_with(label))?;
    line.trim_start()[label.len()..]
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// The filter that measures the loudness of a sound; [`read_loudness`] reads what it says at its end. (loudnorm measures
/// too, but reads up to half a unit low: -33.3 where two tones make -33.0.)
pub const READ_LOUDNESS: &str = "ebur128=framelog=quiet:peak=true";

/// What [`READ_LOUDNESS`] found, from ffmpeg's messages.
pub fn read_loudness(stderr: &str) -> Option<Loudness> {
    Some(Loudness {
        integrated: summary_value(stderr, "Integrated loudness:", "I:")?,
        true_peak: summary_value(stderr, "True peak:", "Peak:").unwrap_or(-70.0),
    })
}

/// Measures all of `src` with ffmpeg's ebur128 filter.
pub async fn measure_loudness(src: &Path) -> Result<Loudness> {
    measure_loudness_span(src, None).await
}

/// Measures `src` from `span.0` seconds for `span.1` seconds (all of it with `None`): a clip plays only part of its file.
pub async fn measure_loudness_span(src: &Path, span: Option<(f64, f64)>) -> Result<Loudness> {
    let mut args: Vec<OsString> = vec![];
    if let Some((from, len)) = span {
        args.extend([
            "-ss".into(),
            format!("{from:.3}").into(),
            "-t".into(),
            format!("{len:.3}").into(),
        ]);
    }
    measure(args, src).await
}

/// Measures the files a concat list names (`file 'name'` lines, beside it), one after another as one sound.
pub async fn measure_joined(list: &Path) -> Result<Loudness> {
    measure(
        ["-f", "concat", "-safe", "0"].map(OsString::from).into(),
        list,
    )
    .await
}

async fn measure(before: Vec<OsString>, src: &Path) -> Result<Loudness> {
    let mut args: Vec<OsString> = ["-hide_banner", "-nostats"].map(OsString::from).into();
    args.extend(before);
    args.push("-i".into());
    args.push(src.as_os_str().to_owned());
    args.extend(["-vn", "-af", READ_LOUDNESS, "-f", "null", "-"].map(OsString::from));
    let out = run(&ffmpeg_path()?, &args, RunOpts::default()).await?;
    read_loudness(&out.stderr)
        .ok_or_else(|| crate::MediaError::Parse(format!("no loudness for {}", src.display())))
}

#[cfg(test)]
mod tests {
    use super::summary_value;

    #[test]
    fn reads_the_summary_not_the_frame_log() {
        let s = "[Parsed_ebur128_0 @ 0] t: 1 M: -30 S: -30 I: -31.0 LUFS\n[Parsed_ebur128_0 @ 0] Summary:\n\n  Integrated loudness:\n    I:         -27.7 LUFS\n    Threshold: -38.0 LUFS\n\n  True peak:\n    Peak:       -3.6 dBFS\n";
        assert_eq!(summary_value(s, "Integrated loudness:", "I:"), Some(-27.7));
        assert_eq!(summary_value(s, "True peak:", "Peak:"), Some(-3.6));
    }
}
