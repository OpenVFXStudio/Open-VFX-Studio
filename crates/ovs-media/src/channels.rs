use std::ffi::OsString;
use std::path::Path;

use crate::{MediaError, Result, RunOpts, ffprobe_path, run};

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
