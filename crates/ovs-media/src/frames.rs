//! A file's own pictures, each at its own time. Everything else in OVS reads a file on the project's frame grid
//! ([`crate::grid`]); slow motion shows what lies between two of its lines.
use std::ffi::OsString;
use std::path::Path;

use serde_json::Value;

use crate::bin::{ffprobe_path, os, run};
use crate::{KEEP_FILTERS, MediaError, PicturesIn, Pixels, Probe, Result, RunOpts};

/// Seconds read past what is asked for: pictures lie in a file in another order than they are shown.
const SLACK: f64 = 1.0;

/// When the pictures of `file` are shown, in seconds from its start: at least those from `from` to `to`, with the last one
/// before and the first one after them where the file has them. `info` is the file's own.
pub async fn picture_times(file: &Path, info: &Probe, (from, to): (f64, f64)) -> Result<Vec<f64>> {
    // From the picture everything after can be read from, a little before.
    let from = (from - SLACK).max(0.0);
    let start = start_of(file).await?;
    let mut args: Vec<OsString> = ["-v", "error", "-select_streams", "v:0", "-read_intervals"]
        .map(os)
        .into();
    let first = if from > 0.0 {
        format!("{:.6}", from + start)
    } else {
        String::new()
    };
    args.push(os(format!("{first}%{:.6}", to + start + SLACK)));
    args.extend(["-show_entries", "packet=pts_time,flags", "-of", "json"].map(os));
    args.push(file.as_os_str().to_owned());
    let out = run(&ffprobe_path()?, &args, RunOpts::default()).await?;
    let said: Value =
        serde_json::from_str(&out.stdout).map_err(|e| MediaError::Parse(e.to_string()))?;
    let packets = said["packets"].as_array().cloned().unwrap_or_default();
    let mut times = times_of(&packets, start)
        .unwrap_or_else(|| evenly(info.fps.unwrap_or(30.0), info.duration_sec, from, to));
    // Past the first one after `to` some may be missing.
    let kept = times.partition_point(|t| *t <= to) + 1;
    times.truncate(kept);
    Ok(times)
}

/// The time the container calls its start: ffmpeg counts every read from there.
async fn start_of(file: &Path) -> Result<f64> {
    let mut args: Vec<OsString> = ["-v", "error", "-show_entries", "format=start_time"]
        .map(os)
        .into();
    args.extend(["-of", "default=nk=1:nw=1"].map(os));
    args.push(file.as_os_str().to_owned());
    let out = run(&ffprobe_path()?, &args, RunOpts::default()).await?;
    Ok(out.stdout.trim().parse().unwrap_or(0.0))
}

/// The times of `packets` in order, counted from `start`, without those the file says are not shown; none when one of them
/// has no time.
fn times_of(packets: &[Value], start: f64) -> Option<Vec<f64>> {
    let shown = packets
        .iter()
        .filter(|p| !p["flags"].as_str().is_some_and(|f| f.contains('D')));
    let mut times = shown
        .map(|p| Some(p["pts_time"].as_str()?.parse::<f64>().ok()? - start))
        .collect::<Option<Vec<f64>>>()?;
    times.retain(|t| *t > -1e-6);
    times.sort_by(f64::total_cmp);
    (!times.is_empty()).then_some(times)
}

/// For a file that says no times: `fps` a second.
fn evenly(fps: f64, long: f64, from: f64, to: f64) -> Vec<f64> {
    let first = ((from * fps).floor() as i64 - 1).max(0);
    let end = ((long * fps).round() as i64).max(first + 1);
    let last = (((to + SLACK) * fps).ceil() as i64 + 1).min(end);
    (first..last.max(first + 1))
        .map(|n| n as f64 / fps)
        .collect()
}

/// Reads the pictures of `file` from the one at `times[first]` on, every one of them, in RGB as they are seen. `times` are
/// [`picture_times`]'; `info` is the file's own.
pub fn own_pictures(file: &Path, info: &Probe, times: &[f64], first: usize) -> Result<PicturesIn> {
    let mut args: Vec<OsString> = KEEP_FILTERS.map(os).into();
    // Between it and the one before, so that no rounding takes the wrong one.
    let ss = match first {
        0 => times[0] - 0.001,
        k => (times[k - 1] + times[k]) / 2.0,
    };
    let mut filters = info.colours().read(None)?;
    // Not to it at once: where a picture that others need is shown after it, ffmpeg goes to that one and leaves out those before.
    let early = (ss - SLACK).max(0.0);
    if early > 0.0 {
        args.extend([os("-ss"), os(format!("{early:.6}"))]);
    }
    if info.pixel_shape != 1.0 {
        filters = format!("{},{filters}", crate::SQUARE_PIXELS);
    }
    if ss > 0.0 {
        filters = format!("select=gte(t\\,{:.6}),{filters}", ss - early);
    }
    args.extend([os("-i"), file.as_os_str().to_owned(), os("-vf")]);
    args.push(os(filters));
    args.extend(["-fps_mode", "passthrough"].map(os));
    PicturesIn::open(args, seen_size(info), Pixels::Rgb)
}

/// How large `info`'s pictures are as they are seen: turned as the file says, their pixels made square.
pub fn seen_size(info: &Probe) -> (u32, u32) {
    info.shown().unwrap_or((2, 2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn times_are_in_order_from_the_files_start_without_what_is_not_shown() {
        let p = |t: &str, f: &str| json!({ "pts_time": t, "flags": f });
        let packets = [
            p("0.500000", "K__"),
            p("0.600000", "___"),
            p("0.533333", "___"),
            p("0.566667", "_D_"),
        ];
        let got = times_of(&packets, 0.5).unwrap();
        let near = |a: &[f64], b: &[f64]| {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6)
        };
        assert!(near(&got, &[0.0, 0.033333, 0.1]), "{got:?}");
        assert!(times_of(&[json!({ "flags": "K__" })], 0.0).is_none());
        assert!(times_of(&[], 0.0).is_none());
        assert!(near(
            &evenly(10.0, 0.5, 0.0, 9.0),
            &[0.0, 0.1, 0.2, 0.3, 0.4]
        ));
    }
}
