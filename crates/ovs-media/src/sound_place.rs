//! Sound keeps its place in its file. A file's sound can start later than its picture (screen recordings, a cut that
//! copies the streams), and a decoder gives nothing for the first moments after a seek in some files (Matroska, WebM).
//! ffmpeg says so in the time stamps only: samples written one after another, or counted from the first one there is
//! (`asetpts=PTS-STARTPTS`), come too early by that much. Whoever reads a source's sound puts [`KEEP_PLACE`] first.
use std::ffi::OsString;
use std::path::Path;

use crate::bin::{ffprobe_path, os, run};
use crate::js::{js_num, js_round};
use crate::{Result, RunOpts};

/// The filter that puts silence where the file has no sound: before its start, counted from where the reading starts,
/// and in holes of more than a tenth of a second. Sound that is all there passes through unchanged. What comes under two
/// milliseconds late is the rounding of the time stamps (whole milliseconds in Matroska), not a gap. Before the sound is
/// put at another rate: after that a sound at 44.1 kHz comes out up to half a sample off, by where the reading started.
pub const KEEP_PLACE: &str = "aresample=async=1:min_comp=0.002:first_pts=0";

/// How many seconds before the first sound it wants a read of a source starts. A decoder that starts in the middle of a
/// compressed sound gives silence, or something else, until it has what the sound there was built on: the block before
/// (AAC, Vorbis), 80 ms (Opus), the bits an MP3 keeps in the frames before (up to a dozen of them at a low bit rate).
/// The reader drops the lead again, once [`KEEP_PLACE`] has put every sound in its place.
pub const SOUND_LEAD: f64 = 0.25;

/// The arguments, before `-i`, that start a read of a sound at `at` seconds. None for the file's start: a seek there
/// leaves out what an AAC file has before its first sample to build it on, and its first 20 ms are a hole.
pub fn sound_from(at: f64) -> Vec<String> {
    if at <= 0.0 {
        return vec![];
    }
    vec!["-ss".into(), js_num(js_round(at * 1e6) / 1e6)]
}

/// Whether the first sound stream of `src` starts after the file does.
pub async fn sound_starts_late(src: &Path) -> Result<bool> {
    let mut args: Vec<OsString> = ["-v", "error", "-select_streams", "a:0", "-show_entries"]
        .map(os)
        .into();
    args.extend(["stream=start_time:format=start_time", "-of", "json"].map(os));
    args.push(src.as_os_str().to_owned());
    let out = run(&ffprobe_path()?, &args, RunOpts::default()).await?;
    Ok(late(&out.stdout))
}

fn late(ffprobe: &str) -> bool {
    let v: serde_json::Value = serde_json::from_str(ffprobe).unwrap_or_default();
    let sec = |v: &serde_json::Value| v["start_time"].as_str()?.parse::<f64>().ok();
    match (sec(&v["streams"][0]), sec(&v["format"])) {
        (Some(sound), Some(file)) => sound - file > 0.002,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_is_later_than_the_file() {
        let of = |sound: &str, file: &str| {
            late(&format!(
                r#"{{"streams":[{{"start_time":"{sound}"}}],"format":{{"start_time":"{file}"}}}}"#
            ))
        };
        assert!(of("0.976000", "0.000000"));
        assert!(!of("0.000000", "0.000000"));
        assert!(!of("1.400000", "1.400000"));
        assert!(!of("-0.007000", "-0.007000"));
        assert!(!late(r#"{"streams":[],"format":{}}"#));
        assert!(!late(""));
    }
}
