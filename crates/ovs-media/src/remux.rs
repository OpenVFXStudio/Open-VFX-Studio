//! Remux a streamed recording (MediaRecorder writes WebM/Matroska with no duration or cues) into a seekable file.

use crate::{Result, RunOpts, ffmpeg_path, run, with_temp_output};
use std::ffi::OsString;
use std::path::Path;

/// Copy every stream of `input` into `output` without re-encoding; ffmpeg writes the duration and cues.
/// The output container follows the output extension (`.mkv` / `.webm`). Atomic: ffmpeg writes a temp file beside
/// `output`, renamed over it only on success; on failure `output` is untouched and no temp file is left. `input` is
/// never changed (`output` may even be `input` itself).
pub async fn remux(input: &Path, output: &Path) -> Result<()> {
    let ffmpeg = ffmpeg_path()?;
    with_temp_output(output, |tmp| async move {
        let mut args: Vec<OsString> = [
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-fflags",
            "+genpts",
            "-i",
        ]
        .map(OsString::from)
        .into();
        args.push(input.as_os_str().to_owned());
        args.extend(
            ["-map", "0", "-c", "copy", "-avoid_negative_ts", "make_zero"].map(OsString::from),
        );
        args.push(tmp.into_os_string());
        run(&ffmpeg, &args, RunOpts::default()).await?;
        Ok(())
    })
    .await
}

/// The name a raw recording gets once remuxed: `screen.rec.mkv` -> `screen.mkv`.
pub fn final_name(raw: &str) -> String {
    match raw.rsplit_once('.') {
        Some((stem, ext)) => match stem.strip_suffix(".rec") {
            Some(base) => format!("{base}.{ext}"),
            None => raw.to_owned(),
        },
        None => raw.to_owned(),
    }
}
