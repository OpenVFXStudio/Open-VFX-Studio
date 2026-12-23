//! Several moments of the video on one picture, for an agent that looks a part over: a sheet of frames with the time of
//! each beneath it. A model pays for a picture by its size, so nine moments here cost it what one full frame does.
use std::ffi::OsString;

use futures::{StreamExt, TryStreamExt};

use crate::errors::{ApiError, ApiResult};
use crate::frame::{FrameReq, render_frame_rgb, size_at};

/// The most moments on one sheet: more would be too small to judge.
pub const MOST: usize = 16;

/// The sheet's own limits in pixels, and the widest a frame on it is.
const WIDE: i64 = 1920;
const HIGH: i64 = 1200;
const FRAME_WIDE: i64 = 960;
/// Between two frames.
const GAP: i64 = 4;
/// The strip under a frame its time stands in.
const STRIP: i64 = 28;
/// A dot of a digit, in pixels.
const DOT: i64 = 3;
/// How many frames are made at a time: each is an ffmpeg, and with scenes a browser page.
const AT_ONCE: usize = 3;

const GROUND: [u8; 3] = [32, 32, 32];
const INK: [u8; 3] = [240, 240, 240];

/// How `n` frames of a `w`×`h` project lie on the sheet: `(columns, frame width)`, the arrangement with the largest
/// frames.
fn arrange(n: usize, w: i64, h: i64) -> (i64, i64) {
    let n = n as i64;
    (1..=n)
        .map(|cols| {
            let rows = (n + cols - 1) / cols;
            let room_w = (WIDE - GAP * (cols - 1)) / cols;
            let room_h = (HIGH - GAP * (rows - 1)) / rows - STRIP;
            (cols, room_w.min(room_h * w / h).min(FRAME_WIDE).min(w))
        })
        // The first of equals has the fewest columns and may leave places empty: the last one is taken.
        .max_by_key(|&(_, wide)| wide)
        .map_or((1, 2), |(cols, wide)| (cols, (wide / 2 * 2).max(2)))
}

/// A digit's five by seven dots, a row a number (the highest of its five bits is the left dot).
fn dots(c: char) -> [u8; 7] {
    match c {
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [31, 2, 4, 2, 1, 17, 14],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 30, 1, 1, 17, 14],
        '6' => [6, 8, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 2, 12],
        '.' => [0, 0, 0, 0, 0, 12, 12],
        's' => [0, 0, 14, 16, 14, 1, 30],
        _ => [0; 7],
    }
}

/// The time a frame is at, as the tools take it: `12.4 s`.
fn time(at: i64, fps: f64) -> String {
    let t = format!("{:.2}", at as f64 / fps);
    let t = t.strip_suffix('0').unwrap_or(&t);
    format!("{t} s")
}

/// The sheet's pixels while it is put together.
struct Sheet {
    w: i64,
    h: i64,
    px: Vec<u8>,
}

impl Sheet {
    fn new(w: i64, h: i64) -> Sheet {
        let px = GROUND.repeat((w * h) as usize);
        Sheet { w, h, px }
    }

    fn put(&mut self, x: i64, y: i64, c: [u8; 3]) {
        if (0..self.w).contains(&x) && (0..self.h).contains(&y) {
            let i = ((y * self.w + x) * 3) as usize;
            self.px[i..i + 3].copy_from_slice(&c);
        }
    }

    fn frame(&mut self, x: i64, y: i64, wide: i64, picture: &[[u8; 3]]) {
        for (i, &c) in picture.iter().enumerate() {
            let i = i as i64;
            self.put(x + i % wide, y + i / wide, c);
        }
    }

    fn words(&mut self, x: i64, y: i64, text: &str) {
        for (n, c) in text.chars().enumerate() {
            let left = x + n as i64 * 6 * DOT;
            for (row, bits) in (0..).zip(dots(c)) {
                for col in (0..5).filter(|col| bits & (16 >> col) != 0) {
                    for i in 0..DOT * DOT {
                        let (dx, dy) = (col * DOT + i % DOT, row * DOT + i / DOT);
                        self.put(left + dx, y + dy, INK);
                    }
                }
            }
        }
    }
}

/// The frames `at` (in the order given: left to right, then down) as one JPEG. `of` has the project and the sequence; its
/// own `at` and `width` do not count.
pub async fn render_sheet(of: FrameReq, at: &[i64]) -> ApiResult<Vec<u8>> {
    if at.is_empty() || at.len() > MOST {
        return Err(ApiError::invalid(format!("at: 1 to {MOST} frames")));
    }
    let project = &of.state.project;
    let (pw, ph, fps) = (project.width, project.height, project.fps);
    let (cols, wide) = arrange(at.len(), pw, ph);
    let (w, h) = size_at(project, wide);
    let one = |at: i64| {
        let o = FrameReq {
            project_dir: of.project_dir.clone(),
            state: of.state.clone(),
            sequence_id: of.sequence_id.clone(),
            at,
            width: Some(w),
            scene_runtime: of.scene_runtime.clone(),
            effect_rig: of.effect_rig.clone(),
        };
        async move {
            render_frame_rgb(o).await.map_err(|mut e| {
                e.message = format!("at {}: {}", time(at, fps), e.message);
                e
            })
        }
    };
    let all: Vec<_> = at.iter().map(|&a| one(a)).collect();
    let pictures: Vec<Vec<[u8; 3]>> = futures::stream::iter(all)
        .buffered(AT_ONCE)
        .try_collect()
        .await?;

    let rows = (at.len() as i64 + cols - 1) / cols;
    let mut sheet = Sheet::new(cols * (w + GAP) - GAP, rows * (h + STRIP + GAP) - GAP);
    for (i, (&a, picture)) in (0..).zip(at.iter().zip(&pictures)) {
        let (x, y) = (i % cols * (w + GAP), i / cols * (h + STRIP + GAP));
        sheet.frame(x, y, w, picture);
        sheet.words(x + 6, y + h + (STRIP - 7 * DOT) / 2, &time(a, fps));
    }
    jpeg(&of.project_dir, (sheet.w, sheet.h), &sheet.px).await
}

/// RGB pixels of a picture `(w, h)` large as a JPEG.
pub(crate) async fn jpeg(
    project_dir: &std::path::Path,
    (w, h): (i64, i64),
    px: &[u8],
) -> ApiResult<Vec<u8>> {
    let internal = |e: std::io::Error| ApiError::internal(e.to_string());
    let ffmpeg = tokio::task::spawn_blocking(ovs_media::ffmpeg_path)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;
    // Gone with everything in it, also when nobody waits for the sheet any more.
    let dir = ovs_media::cache_of(project_dir).join("frames");
    let scratch = ovs_media::TempDir::new_in(&dir, "sheet")
        .await
        .map_err(internal)?;
    let (raw, out) = (
        scratch.path().join("sheet.rgb"),
        scratch.path().join("sheet.jpg"),
    );
    // Not flushed: scratch of one sheet.
    tokio::fs::write(&raw, px).await.map_err(internal)?;
    let size = format!("{w}x{h}");
    let mut args: Vec<OsString> = ["-y", "-hide_banner", "-v", "error", "-f", "rawvideo"]
        .into_iter()
        .chain(["-pix_fmt", "rgb24", "-s", &size, "-i"])
        .map(OsString::from)
        .collect();
    args.push(raw.clone().into_os_string());
    // A JPEG's own colours: BT.601, full range.
    let to = "scale=out_color_matrix=bt601:out_range=pc,format=yuvj420p";
    for a in ["-vf", to, "-frames:v", "1", "-q:v", "3", "-f", "image2"] {
        args.push(a.into());
    }
    args.push(out.clone().into_os_string());
    ovs_media::run(&ffmpeg, &args, ovs_media::RunOpts::default()).await?;
    tokio::fs::read(&out).await.map_err(internal)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every number of frames fits the sheet, and nine wide ones come three by three at a size worth looking at.
    #[test]
    fn the_frames_are_as_large_as_the_sheet_allows() {
        for (w, h) in [
            (1920, 1080),
            (1080, 1920),
            (3840, 1634),
            (1080, 1080),
            (320, 180),
        ] {
            for n in 1..=MOST {
                let (cols, wide) = arrange(n, w, h);
                let rows = (n as i64 + cols - 1) / cols;
                let high = wide * h / w;
                assert!(cols * (wide + GAP) - GAP <= WIDE, "{n} of {w}x{h}");
                assert!(rows * (high + STRIP + GAP) - GAP <= HIGH, "{n} of {w}x{h}");
                assert!(wide <= w && wide % 2 == 0);
            }
        }
        assert_eq!(arrange(9, 1920, 1080), (3, 636));
        assert_eq!(arrange(16, 1920, 1080), (4, 476));
        assert!(arrange(9, 1080, 1920).1 >= 300);
    }

    #[test]
    fn a_time_is_what_the_tools_take() {
        assert_eq!(time(0, 30.0), "0.0 s");
        assert_eq!(time(372, 30.0), "12.4 s");
        assert_eq!(time(1, 24.0), "0.04 s");
        for c in "0123456789.s".chars() {
            assert_ne!(dots(c), [0; 7], "{c}");
        }
    }
}
