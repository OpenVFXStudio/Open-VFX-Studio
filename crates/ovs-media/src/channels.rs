use std::ffi::OsString;
use std::path::Path;

use crate::{MediaError, Result, RunOpts, ffprobe_path, run};

/// The samples a second and the channels of a file's sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoundShape {
    pub rate: u32,
    pub channels: u32,
}

/// The shape of the first sound stream of `file`; an error when it has none.
pub async fn sound_shape(file: &Path) -> Result<SoundShape> {
    let mut args: Vec<OsString> = [
        "-v",
        "error",
        "-select_streams",
        "a:0",
        "-show_entries",
        "stream=sample_rate,channels",
        "-of",
        "default=nw=1",
    ]
    .map(OsString::from)
    .into();
    args.push(file.as_os_str().to_owned());
    let out = run(&ffprobe_path()?, &args, RunOpts::default()).await?;
    let get = |k: &str| {
        out.stdout
            .lines()
            .find_map(|l| l.trim().strip_prefix(k)?.strip_prefix('=')?.parse().ok())
    };
    match (get("sample_rate"), get("channels")) {
        (Some(rate), Some(channels)) => Ok(SoundShape { rate, channels }),
        _ => Err(MediaError::Parse(format!(
            "{} has no sound",
            file.display()
        ))),
    }
}

/// How many channels the sound of `file` has (its first sound stream, the one that is played), None without sound.
pub async fn channels(file: &Path) -> Result<Option<u32>> {
    let mut args: Vec<OsString> = [
        "-v",
        "error",
        "-select_streams",
        "a:0",
        "-show_entries",
        "stream=channels",
        "-of",
        "default=nk=1:nw=1",
    ]
    .map(OsString::from)
    .into();
    args.push(file.as_os_str().to_owned());
    let out = run(&ffprobe_path()?, &args, RunOpts::default()).await?;
    match out.stdout.lines().map(str::trim).find(|l| !l.is_empty()) {
        None => Ok(None),
        Some(n) => n.parse().map(Some).map_err(|_| {
            MediaError::Parse(format!("no channel count in {}: {n:?}", file.display()))
        }),
    }
}
