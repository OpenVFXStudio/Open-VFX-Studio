//! Where the picture of a video stands still. A recording of slides or of a window holds no new picture for as long as
//! nothing moves, so what is shown at a cut may lie minutes before it: a read that starts there has to begin at that
//! picture ([`Stills::lead`]).
use crate::bin::{ffprobe_path, os, run};
use crate::grid::{GridRead, grid_lead, grid_read_held, last_frame};
use crate::js::js_round;
use crate::{Result, RunOpts};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// Longer than this between two pictures is a still stretch, in seconds: below [`grid_lead`]'s quarter second.
const STILL: f64 = 0.2;

/// The still stretches of a video: from one picture to the next, in seconds of the file, in order. The last has no end.
#[derive(Debug, Clone, PartialEq)]
pub struct Stills(Vec<(f64, f64)>);

impl Stills {
    /// Of a file whose pictures come at `times`. Without any, a read of it starts at its beginning.
    fn new(mut times: Vec<f64>) -> Stills {
        times.sort_by(f64::total_cmp);
        let next = times.iter().skip(1).copied().chain([f64::INFINITY]);
        let mut all: Vec<_> = (times.iter().copied().zip(next))
            .filter(|(a, b)| b - a > STILL)
            .collect();
        if all.is_empty() {
            all.push((0.0, f64::INFINITY));
        }
        Stills(all)
    }

    /// How many frames early a read from frame `first` starts so that the picture shown there is in it: [`grid_lead`],
    /// or back to where a still stretch around it begins.
    pub fn lead(&self, first: i64, fps: f64) -> i64 {
        // A frame of room at both ends: a picture may count for the frame before or after by rounding.
        let around = (self.0.iter())
            .filter(|(a, b)| (a * fps).floor() as i64 <= first && (b * fps).ceil() as i64 >= first)
            .map(|(a, _)| first - (a * fps).floor() as i64 + 1);
        around.chain([grid_lead(fps)]).max().unwrap_or(0)
    }

    /// How many frames the file has a picture for: up to the one its last picture is first shown on.
    pub fn frames(&self, fps: f64) -> i64 {
        self.0.last().map_or(0, |(a, _)| js_round(a * fps) as i64) + 1
    }
}

/// The still stretches of the video `file`, for one whose pictures may come unevenly ([`crate::Probe::sparse`]). The
/// whole file is read for it, without decoding (an hour of 1080p, 2.4 GB: 3 s, 2026-12-23), once while it stays as it is.
pub async fn stills(file: &Path) -> Result<Arc<Stills>> {
    type Known = HashMap<(PathBuf, u64, Option<SystemTime>), Arc<Stills>>;
    // Held while a file is read: several parts of a render ask for the same one at once.
    static KNOWN: tokio::sync::Mutex<Option<Known>> = tokio::sync::Mutex::const_new(None);
    let m = tokio::fs::metadata(file).await?;
    let key = (file.to_path_buf(), m.len(), m.modified().ok());
    let mut known = KNOWN.lock().await;
    if let Some(s) = known.as_ref().and_then(|k| k.get(&key)) {
        return Ok(s.clone());
    }
    let mut args: Vec<OsString> = [
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "packet=pts_time:format=start_time",
        "-of",
        "compact=nk=1",
    ]
    .map(os)
    .into();
    args.push(file.as_os_str().to_owned());
    let out = run(&ffprobe_path()?, &args, RunOpts::default()).await?;
    let s = Arc::new(Stills::new(times(&out.stdout)));
    known.get_or_insert_default().insert(key, s.clone());
    Ok(s)
}

/// [`grid_read_held`] of the video `file`, whatever it is: a still stretch is read from its picture, and after the last
/// picture that one is held.
pub async fn read_shown(file: &Path, first: i64, frames: i64, fps: f64) -> Result<GridRead> {
    let facts = crate::picture_facts(file);
    let last = (facts.and_then(|f| f.pictures_end)).map_or(first, |end| last_frame(end, fps));
    let first = first.min(last);
    let lead = if facts.is_some_and(|f| f.sparse) {
        stills(file).await?.lead(first, fps)
    } else {
        grid_lead(fps)
    };
    Ok(grid_read_held(first, frames, fps, lead))
}

/// When the pictures come, counted from the file's start as `-ss` counts: `packet|<seconds>` a line, and one
/// `format|<where the file starts>`.
fn times(said: &str) -> Vec<f64> {
    let of = |kind: &'static str| {
        said.lines()
            .map(|l| l.trim().split('|'))
            .filter_map(move |mut f| (f.next() == Some(kind)).then(|| f.next()?.parse().ok())?)
    };
    let start: f64 = of("format").next().unwrap_or(0.0);
    of("packet").map(|t: f64| (t - start).max(0.0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_starts_at_the_picture_that_stands_there() {
        let moving = |from: i64, n: i64| (from..from + n).map(|k| k as f64 / 30.0);
        let s = Stills::new(moving(0, 31).chain(moving(630, 60)).collect());
        assert_eq!(s.frames(30.0), 690);
        // Beside the stretch a quarter second, in it back to its picture (frame 30) and one more.
        assert_eq!(s.lead(20, 30.0), 8);
        assert_eq!(s.lead(330, 30.0), 301);
        assert_eq!(s.lead(629, 30.0), 600);
        assert_eq!(s.lead(640, 30.0), 8);
        // After the last picture (frame 689) that one is shown.
        assert_eq!(s.lead(900, 30.0), 212);
        assert_eq!(Stills::new(vec![]).lead(100, 30.0), 101);
    }

    #[test]
    fn times_count_from_the_files_start() {
        let said =
            "packet|1.500000\r\npacket|N/A\r\npacket|2.000000|side_data|\r\nformat|1.400000\r\n";
        let t = times(said);
        assert_eq!(t.len(), 2);
        assert!((t[0] - 0.1).abs() < 1e-9 && (t[1] - 0.6).abs() < 1e-9);
    }
}
