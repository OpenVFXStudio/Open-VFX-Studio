//! Reading a video file on the project's frame grid. A file whose rate is not the project's is put on it by ffmpeg's
//! `fps`, which by itself lays its grid from the first frame it is given: a read that starts elsewhere (a render chunk,
//! a reversed piece) then picks other source frames than a read from the clip's in point, one source frame off past
//! the boundary. [`grid_read`] lays the grid from the file's start instead, so every read of frame `n` picks the
//! frame a single read through the whole file picks: the latest source frame whose time rounds to `n` or before
//! (`fps`'s nearest rounding, half up). An in point is a whole project frame, so this is the grid from the in point.
//!
//! How: the read starts [`grid_lead`] frames early (`-ss`, so the frame just before the first one is there), `setpts`
//! puts back the time `-ss` took off (in the stream's own ticks, as ffmpeg took it off: exact), `settb` puts the times
//! in a thousandth of a project frame (exact for the usual ticks), `fps` lays its grid from the read's start (a whole
//! frame of the grid, so its rounding works on whole thousandths: a tie rounds the same way in every read) and pads
//! with the first frame when there is none before, and `trim` drops the lead.
use crate::js::{js_num, js_round};

/// A read of a file on the grid: `-ss <ss> -t <t> -i <file>`, then `filters` first in its chain. Output frames come
/// out from `first`, their timestamps the frame numbers of the grid (`first` first) in a time base of one frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridRead {
    pub ss: String,
    pub t: String,
    pub filters: Vec<String>,
}

/// Seconds as the graph writes them: rounded to six places (`Math.round(n * 1e6) / 1e6`).
fn sec(n: f64) -> String {
    js_num(js_round(n * 1e6) / 1e6)
}

/// How many frames before the first one a read starts: a quarter of a second, so the source frame shown at the first
/// one is read whenever the source has four frames a second or more.
pub fn grid_lead(fps: f64) -> i64 {
    (fps / 4.0).ceil().max(1.0) as i64
}

/// Reads `frames` frames from frame `first` (at `fps`, counted from the file's start) on the grid laid from the file's
/// start.
pub fn grid_read(first: i64, frames: i64, fps: f64) -> GridRead {
    let lead = grid_lead(fps).min(first.max(0));
    let from = first - lead;
    let ss = sec(from as f64 / fps);
    let mut filters = vec![];
    // From the file's start nothing was taken off, and a grid from 0 is whole in any time base.
    if from > 0 {
        filters.push(format!("setpts=PTS+round({ss}/TB)"));
        filters.push(format!("settb=1/{}", js_num(js_round(fps * 1000.0))));
    }
    filters.push(format!("fps={}:start_time={ss}", js_num(fps)));
    if first > 0 {
        filters.push(format!("trim=start_pts={first}"));
    }
    GridRead {
        t: sec((frames + lead) as f64 / fps),
        ss,
        filters,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_from_the_start_has_no_lead() {
        let r = grid_read(0, 32, 30.0);
        assert_eq!((r.ss.as_str(), r.t.as_str()), ("0", "1.066667"));
        assert_eq!(r.filters, ["fps=30:start_time=0"]);
    }

    #[test]
    fn a_later_read_starts_a_quarter_second_early_and_drops_the_lead() {
        let r = grid_read(480, 50, 30.0);
        // 8 frames early: 472/30 s.
        assert_eq!((r.ss.as_str(), r.t.as_str()), ("15.733333", "1.933333"));
        assert_eq!(
            r.filters,
            [
                "setpts=PTS+round(15.733333/TB)",
                "settb=1/30000",
                "fps=30:start_time=15.733333",
                "trim=start_pts=480"
            ]
        );
    }

    #[test]
    fn the_lead_stops_at_the_file_start_and_ntsc_rates_keep_whole_ticks() {
        let r = grid_read(3, 10, 29.97);
        assert_eq!(r.ss, "0");
        assert_eq!(r.filters, ["fps=29.97:start_time=0", "trim=start_pts=3"]);
        assert_eq!(grid_read(100, 10, 29.97).filters[1], "settb=1/29970");
        assert_eq!(grid_lead(29.97), 8);
        assert_eq!(grid_lead(60.0), 15);
        assert_eq!(grid_lead(2.0), 1);
    }
}
