//! Speed media: the files a clip with speed is played from, made once and cached under `<project>/cache/speed/`:
//! [`reversed_file`] here, the clip's sound in [`crate::speed_sound`]. See "Clip speed" in the stage 2 spec and plan,
//! in Open-VFX-Studio-dev (2026-12-17-effects-keyframes-speed-design, 2026-12-17-clip-speed).
use std::io;
use std::path::{Path, PathBuf};

use ovs_media::{ReverseOpts, detect_encoders, reverse_range};

use crate::js::js_num;
use crate::scene::{RenderError, sha};

pub(crate) fn bad(m: impl Into<String>) -> RenderError {
    RenderError::BadRequest(m.into())
}

/// A file's identity for a cache key: its path, size and modification time.
pub(crate) fn stamp(src: &Path) -> io::Result<String> {
    let m = std::fs::metadata(src)?;
    let t = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    Ok(format!("{}|{}|{t}", src.to_string_lossy(), m.len()))
}

/// The end of making the cached file `dest`: a failure after which `dest` exists anyway is a cache hit. Two callers
/// (the preview and a render) can miss the same file at once; the second one's rename onto the first one's file can
/// fail (Windows refuses while the file is open), and its file is the same.
pub(crate) async fn made_or_cached<E>(dest: &Path, made: Result<(), E>) -> Result<PathBuf, E> {
    match made {
        Ok(()) => Ok(dest.to_path_buf()),
        Err(_) if tokio::fs::try_exists(dest).await.unwrap_or(false) => Ok(dest.to_path_buf()),
        Err(e) => Err(e),
    }
}

/// Where [`reversed_file`] keeps the reversed intermediate of `src`'s range `[in, out)` (frames at `fps`), and how it is
/// encoded: `<project>/cache/speed/<hash>.mkv`; `utvideo` when the source has alpha or there is no NVENC, else
/// `h264_nvenc` at high quality (`-cq 16`), as the effect cache.
struct ReversedDest {
    dest: PathBuf,
    encoder: &'static str,
    quality: &'static [&'static str],
}

async fn reversed_dest(
    src: &Path,
    range: (i64, i64),
    fps: f64,
    alpha: bool,
    project_dir: &Path,
) -> Result<ReversedDest, RenderError> {
    if range.0 < 0 || range.1 <= range.0 || !(fps.is_finite() && fps > 0.0) {
        return Err(bad(format!(
            "a reversed clip needs a range with in < out and fps above 0, not {range:?} at {fps}"
        )));
    }
    let nvenc = !alpha
        && detect_encoders()
            .await?
            .available
            .iter()
            .any(|e| e == "h264_nvenc");
    let (encoder, quality): (&str, &[&str]) = if nvenc {
        (
            "h264_nvenc",
            &["-preset", "p5", "-rc", "vbr", "-cq", "16", "-b:v", "0"],
        )
    } else {
        ("utvideo", &[])
    };
    let hash = sha(&[
        b"speed-reversed-1",
        stamp(src)?.as_bytes(),
        format!("{}-{}", range.0, range.1).as_bytes(),
        js_num(fps).as_bytes(),
        if alpha { b"alpha" } else { b"opaque" },
        encoder.as_bytes(),
    ]);
    let dest = project_dir
        .join("cache")
        .join("speed")
        .join(format!("{hash}.mkv"));
    Ok(ReversedDest {
        dest,
        encoder,
        quality,
    })
}

/// Whether [`reversed_file`] would find this intermediate in the cache (so making it is no work).
pub async fn reversed_cached(
    src: &Path,
    range: (i64, i64),
    fps: f64,
    alpha: bool,
    project_dir: &Path,
) -> Result<bool, RenderError> {
    let d = reversed_dest(src, range, fps, alpha, project_dir).await?;
    Ok(tokio::fs::try_exists(&d.dest).await?)
}

/// The render's reversed intermediate of a clip's shown range `[in, out)` (frames at `fps`), cached at
/// `<project>/cache/speed/<hash>.mkv` ([`reversed_dest`]). `run`'s cancel token stops it (nothing is left behind);
/// its progress is called with 0..1 once per one-second piece.
pub async fn reversed_file(
    src: &Path,
    range: (i64, i64),
    fps: f64,
    alpha: bool,
    project_dir: &Path,
) -> Result<PathBuf, RenderError> {
    reversed_file_run(src, range, fps, alpha, project_dir, ReverseRun::default()).await
}

/// A cancel token and a progress callback for [`reversed_file_run`].
#[derive(Default)]
pub struct ReverseRun {
    pub cancel: Option<ovs_media::CancellationToken>,
    pub on_progress: Option<ovs_media::ProgressFn>,
}

/// [`reversed_file`] with a cancel token and progress.
pub async fn reversed_file_run(
    src: &Path,
    range: (i64, i64),
    fps: f64,
    alpha: bool,
    project_dir: &Path,
    run: ReverseRun,
) -> Result<PathBuf, RenderError> {
    let ReversedDest {
        dest,
        encoder,
        quality,
    } = reversed_dest(src, range, fps, alpha, project_dir).await?;
    if tokio::fs::try_exists(&dest).await? {
        touch(&dest);
        return Ok(dest);
    }
    let mut opts = ReverseOpts::new(fps);
    opts.encoder = Some(encoder.to_string());
    opts.quality_args = quality.iter().map(|s| s.to_string()).collect();
    opts.alpha = alpha;
    opts.cancel = run.cancel;
    opts.on_progress = run.on_progress;
    made_or_cached(
        &dest,
        reverse_range(src, range.0, range.1 - range.0, &dest, opts).await,
    )
    .await
    .map_err(RenderError::from)
}

/// The output frame of each file frame a clip with speed reads, for the render's `setpts` (and stage 3's pump).
/// `shown[t]` is the file frame output frame `t` shows, never decreasing (a reversed clip's file is its reversed
/// intermediate). For file frames `first..=last + 1` (`last` the last shown): the first `t` with `shown[t] >= j`, and
/// past the last shown frame `shown.len()`. A frame never shown so shares the next shown one's output frame (`fps`
/// keeps the later of two frames on one output frame), and the frame after the last puts it after the window.
pub fn frame_pts(shown: &[i64], first: i64) -> Vec<i64> {
    let Some(&last) = shown.last() else {
        return vec![];
    };
    let mut out = Vec::with_capacity((last - first + 2).max(0) as usize);
    let mut t = 0;
    for j in first..=last + 1 {
        while t < shown.len() && shown[t] < j {
            t += 1;
        }
        out.push(t as i64);
    }
    out
}

/// Where [`reversed_file`] keeps (or would keep) the intermediate for these arguments.
pub async fn reversed_path(
    src: &Path,
    range: (i64, i64),
    fps: f64,
    alpha: bool,
    project_dir: &Path,
) -> Result<PathBuf, RenderError> {
    Ok(reversed_dest(src, range, fps, alpha, project_dir)
        .await?
        .dest)
}

/// Marks a cached file as used now (its modification time), so pruning the least recently used is real. A file that
/// cannot be touched (read-only, gone) is left as it is.
pub fn touch(path: &Path) {
    if let Ok(f) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_failure_after_another_caller_made_the_file_is_a_hit() {
        let dir = std::env::temp_dir().join(format!("ovs-made-or-cached-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("같은 파일.wav");
        let _ = std::fs::remove_file(&dest);
        let failed = || Err::<(), _>(io::Error::other("rename refused"));
        assert!(made_or_cached(&dest, failed()).await.is_err());
        std::fs::write(&dest, b"made by the other caller").unwrap();
        assert_eq!(made_or_cached(&dest, failed()).await.unwrap(), dest);
        assert_eq!(
            made_or_cached(&dest, Ok::<(), io::Error>(()))
                .await
                .unwrap(),
            dest
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
