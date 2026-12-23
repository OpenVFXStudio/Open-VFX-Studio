//! A file's pictures as small grey frames, on the project's frame grid, handed one by one to work done off the async
//! threads.
use std::ffi::OsString;
use std::ops::ControlFlow;
use std::path::Path;
use std::process::Stdio;

use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::mpsc;

use crate::bin::{ffmpeg_path, os};
use crate::grid::{grid_read, grid_read_held, last_frame};
use crate::{CancellationToken, MediaError, Result};

/// The longest side pictures are measured at: enough for a twentieth of a pixel there, a fifth in full HD.
pub const SMALL_SIDE: u32 = 480;

/// The size a `w`×`h` picture is measured at: its longest side [`SMALL_SIDE`] at most, never made larger.
pub fn small_size(w: u32, h: u32) -> (u32, u32) {
    let k = (f64::from(SMALL_SIDE) / f64::from(w.max(h).max(1))).min(1.0);
    let side = |n: u32| ((f64::from(n) * k).round() as u32).max(1);
    (side(w), side(h))
}

/// Frames ahead of the work.
const AHEAD: usize = 4;

/// Reads frames `[from, from + n)` of `src` (at `fps`, on the file's grid) as `size` grey pictures and gives each to
/// `each` with its number, in order; `each` may stop it. Gives back `state` and how many frames it was given (fewer
/// than `n` when the file ends first).
pub(super) async fn grey_frames<S: Send + 'static>(
    src: &Path,
    (from, n): (i64, i64),
    fps: f64,
    (w, h): (u32, u32),
    cancel: &CancellationToken,
    mut state: S,
    mut each: impl FnMut(&mut S, i64, Vec<u8>) -> ControlFlow<()> + Send + 'static,
) -> Result<(S, i64)> {
    if n < 1 {
        return Ok((state, 0));
    }
    let (mut n, mut grid) = (n, grid_read(from, n + 2, fps));
    if let Some(f) = crate::probe::picture_facts(src).filter(|f| f.sparse) {
        // In a still stretch there is no picture to read on to: the one there is held, as far as the file's pictures go.
        let stills = crate::stills(src).await?;
        let end = f.pictures_end.map_or(0, |end| last_frame(end, fps) + 1);
        n = n.min(end.max(stills.frames(fps)) - from);
        if n < 1 {
            return Ok((state, 0));
        }
        grid = grid_read_held(from, n, fps, stills.lead(from, fps));
    }
    let mut vf = grid.filters;
    vf.push(format!("scale={w}:{h}:flags=area"));
    vf.push("format=gray".into());
    let mut args: Vec<OsString> = ["-hide_banner", "-v", "error", "-nostdin"].map(os).into();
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
        os("-vf"),
        os(vf.join(",")),
        os("-frames:v"),
        os(n.to_string()),
        // They come with their numbers on the grid as times: of a file with sound too, ffmpeg would else fill the time
        // before the first one with copies of it.
        os("-fps_mode"),
        os("passthrough"),
        os("-f"),
        os("rawvideo"),
        os("pipe:1"),
    ]);
    let bin = ffmpeg_path()?;
    let mut cmd = Command::new(&bin);
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(crate::platform::CREATE_NO_WINDOW);
    let mut child = cmd.spawn()?;
    crate::started::note(&bin, child.id());
    let mut stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(AHEAD);
    let work = tokio::task::spawn_blocking(move || {
        let mut k = 0;
        while let Some(f) = rx.blocking_recv() {
            let go = each(&mut state, from + k, f);
            k += 1;
            if go.is_break() {
                break;
            }
        }
        (state, k)
    });
    let bytes = w as usize * h as usize;
    let mut said = String::new();
    let read = async {
        let frames = async {
            let mut whole = true;
            for _ in 0..n {
                let mut f = vec![0u8; bytes];
                if stdout.read_exact(&mut f).await.is_err() {
                    break;
                }
                if tx.send(f).await.is_err() {
                    whole = false;
                    break;
                }
            }
            drop(tx);
            // ffmpeg ends when nobody reads on.
            drop(stdout);
            whole
        };
        tokio::join!(frames, stderr.read_to_string(&mut said)).0
    };
    let whole = tokio::select! {
        r = read => r,
        () = cancel.cancelled() => return Err(MediaError::Cancelled),
    };
    let (state, k) = work
        .await
        .map_err(|e| MediaError::Io(std::io::Error::other(e)))?;
    if whole {
        let status = child.wait().await?;
        if !status.success() {
            return Err(MediaError::Failed {
                bin: bin.display().to_string(),
                code: status
                    .code()
                    .map_or_else(|| "signal".into(), |c| c.to_string()),
                stderr_tail: said.trim().into(),
            });
        }
    }
    Ok((state, k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_measured_small_and_never_made_larger() {
        assert_eq!(small_size(1920, 1080), (480, 270));
        assert_eq!(small_size(1080, 1920), (270, 480));
        assert_eq!(small_size(320, 180), (320, 180));
    }

    /// Inside a long still stretch every frame is there, and none after the file's last picture.
    #[tokio::test]
    async fn frames_of_a_still_stretch_are_the_picture_that_stands_there() {
        let dir = crate::TempDir::new_in(&std::env::temp_dir(), "still 멈춤")
            .await
            .unwrap();
        let file = dir.path().join("slides.mkv");
        let args = [
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=0x202020:s=64x36:r=30:d=22",
            "-vf",
            "drawbox=enable='between(t,0.99,20.99)':color=0x787878:t=fill,drawbox=enable='gte(t,20.99)':color=0xE0E0E0:t=fill,select='lte(n,30)+gte(n,630)'",
            "-fps_mode",
            "vfr",
            "-c:v",
            "mpeg4",
        ];
        let mut args: Vec<OsString> = args.map(os).into();
        args.push(file.clone().into_os_string());
        let ffmpeg = ffmpeg_path().unwrap();
        crate::run(&ffmpeg, &args, crate::RunOpts::default())
            .await
            .unwrap();
        let mut said = vec![];
        for range in [(330, 60), (600, 40), (640, 60)] {
            let each = |s: &mut Vec<u8>, _, f: Vec<u8>| {
                s.push(f[0]);
                ControlFlow::Continue(())
            };
            let cancel = CancellationToken::new();
            let (got, n) = grey_frames(&file, range, 30.0, (64, 36), &cancel, vec![], each)
                .await
                .unwrap();
            assert_eq!(got.len() as i64, n);
            said.push((
                n,
                got.iter().filter(|v| **v > 170).count(),
                got.iter().filter(|v| **v < 76).count(),
            ));
        }
        // How many there are, how many of them bright, and dark.
        assert_eq!(said, [(60, 0, 0), (40, 10, 0), (20, 20, 0)]);
        // One frame, as when something on it is pointed at.
        let grid = crate::read_shown(&file, 500, 1, 30.0).await.unwrap();
        assert_eq!(grid.ss, "0.966667");
    }
}
