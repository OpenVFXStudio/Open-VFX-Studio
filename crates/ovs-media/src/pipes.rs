//! Whole pictures as bytes through ffmpeg, one at a time: out of a file, and into one. For work done on every pixel that
//! no filter does. Dropping either end ends its ffmpeg.
use std::ffi::OsString;
use std::path::Path;
use std::process::Stdio;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::task::JoinHandle;

use crate::bin::{ffmpeg_path, os};
use crate::{MediaError, Result};

/// The bytes of a pixel, as ffmpeg calls them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pixels {
    Rgb,
    Grey,
}

impl Pixels {
    pub fn name(self) -> &'static str {
        match self {
            Pixels::Rgb => "rgb24",
            Pixels::Grey => "gray",
        }
    }

    pub fn bytes(self, (w, h): (u32, u32)) -> usize {
        w as usize * h as usize * if self == Pixels::Rgb { 3 } else { 1 }
    }
}

struct Program {
    child: Child,
    said: JoinHandle<String>,
    bin: String,
}

impl Program {
    fn start(
        args: &[OsString],
        stdin: Stdio,
        stdout: Stdio,
    ) -> Result<(Program, Option<ChildStdin>, Option<ChildStdout>)> {
        let bin = ffmpeg_path()?;
        let mut cmd = Command::new(&bin);
        cmd.args(["-hide_banner", "-v", "error"])
            .args(args)
            .stdin(stdin)
            .stdout(stdout)
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(crate::platform::CREATE_NO_WINDOW);
        let mut child = cmd.spawn()?;
        crate::started::note(&bin, child.id());
        let stderr = child.stderr.take().expect("piped stderr");
        let (i, o) = (child.stdin.take(), child.stdout.take());
        let said = tokio::spawn(first_words(stderr));
        let bin = bin.display().to_string();
        Ok((Program { child, said, bin }, i, o))
    }

    /// Waits for its end; what it said when it did not end well.
    async fn end(mut self) -> Result<()> {
        let status = self.child.wait().await?;
        if status.success() {
            return Ok(());
        }
        Err(MediaError::Failed {
            bin: self.bin,
            code: status.code().map_or("signal".into(), |c| c.to_string()),
            stderr_tail: self.said.await.unwrap_or_default().trim().into(),
        })
    }
}

/// Reads all of it (a full pipe would stop ffmpeg) and keeps the start.
async fn first_words(mut from: impl AsyncRead + Unpin) -> String {
    let (mut kept, mut buf) = (Vec::new(), [0u8; 4096]);
    while let Ok(n @ 1..) = from.read(&mut buf).await {
        if kept.len() < 4096 {
            kept.extend_from_slice(&buf[..n]);
        }
    }
    String::from_utf8_lossy(&kept).into_owned()
}

/// Reads pictures out of whatever `args` (an input and its filters) give.
pub struct PicturesIn {
    program: Option<Program>,
    from: ChildStdout,
    bytes: usize,
}

impl PicturesIn {
    pub fn open(mut args: Vec<OsString>, size: (u32, u32), as_: Pixels) -> Result<PicturesIn> {
        args.insert(0, os("-nostdin"));
        args.extend(
            [
                "-map",
                "0:v:0",
                "-an",
                "-f",
                "rawvideo",
                "-pix_fmt",
                as_.name(),
            ]
            .map(os),
        );
        args.push(os("pipe:1"));
        let (program, _, out) = Program::start(&args, Stdio::null(), Stdio::piped())?;
        Ok(PicturesIn {
            program: Some(program),
            from: out.expect("piped stdout"),
            bytes: as_.bytes(size),
        })
    }

    /// Every picture of `file`, as it is.
    pub fn of(file: &Path, size: (u32, u32), as_: Pixels) -> Result<PicturesIn> {
        let args = vec![os("-i"), file.into(), os("-fps_mode"), os("passthrough")];
        PicturesIn::open(args, size, as_)
    }

    /// The next picture; `None` after the last one.
    pub async fn next(&mut self) -> Result<Option<Vec<u8>>> {
        let mut picture = vec![0u8; self.bytes];
        match self.from.read_exact(&mut picture).await {
            Ok(_) => Ok(Some(picture)),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                match self.program.take() {
                    Some(p) => p.end().await?,
                    None => return Ok(None),
                }
                Ok(None)
            }
            Err(e) => Err(e.into()),
        }
    }
}

/// Writes pictures into a file.
pub struct PicturesOut {
    /// None once a write failed.
    open: Option<(Program, ChildStdin)>,
}

impl PicturesOut {
    /// Without loss (FFV1).
    pub fn create(file: &Path, size: (u32, u32), as_: Pixels, fps: f64) -> Result<PicturesOut> {
        let kept = if as_ == Pixels::Rgb { "bgr0" } else { "gray" };
        PicturesOut::coded(file, size, as_, fps, &["-c:v", "ffv1", "-pix_fmt", kept])
    }

    /// With `code`, what ffmpeg is told for the output (its filters too).
    pub fn coded<S: AsRef<std::ffi::OsStr>>(
        file: &Path,
        size: (u32, u32),
        as_: Pixels,
        fps: f64,
        code: &[S],
    ) -> Result<PicturesOut> {
        let (size, fps) = (format!("{}x{}", size.0, size.1), fps.to_string());
        let mut args: Vec<OsString> = [
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            as_.name(),
            "-s",
            &size,
            "-framerate",
            &fps,
            "-i",
            "pipe:0",
        ]
        .map(os)
        .into();
        args.extend(code.iter().map(|a| a.as_ref().to_owned()));
        args.push(file.into());
        let (program, to, _) = Program::start(&args, Stdio::piped(), Stdio::null())?;
        Ok(PicturesOut {
            open: Some((program, to.expect("piped stdin"))),
        })
    }

    pub async fn write(&mut self, picture: &[u8]) -> Result<()> {
        let Some((_, to)) = &mut self.open else {
            return Err(MediaError::Invalid("the file is not being written".into()));
        };
        match to.write_all(picture).await {
            Ok(()) => Ok(()),
            Err(e) => Err(self.why(e).await),
        }
    }

    /// Why a write failed: what ffmpeg said when it ended by itself (a full disk), not that its pipe is closed.
    async fn why(&mut self, e: std::io::Error) -> MediaError {
        let Some((program, to)) = self.open.take() else {
            return e.into();
        };
        drop(to);
        program.end().await.err().unwrap_or(e.into())
    }

    /// The file is whole after this.
    pub async fn finish(mut self) -> Result<()> {
        if let Some((_, to)) = &mut self.open
            && let Err(e) = to.shutdown().await
        {
            return Err(self.why(e).await);
        }
        match self.open.take() {
            Some((program, to)) => {
                drop(to);
                program.end().await
            }
            None => Err(MediaError::Invalid("the file was not written".into())),
        }
    }
}
