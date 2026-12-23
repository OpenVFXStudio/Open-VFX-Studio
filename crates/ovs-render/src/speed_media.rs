//! Speed media: the files a clip with speed is played from, made once and cached under `<project>/cache/speed/`:
//! [`reversed_file`] here, the clip's sound in [`crate::speed_sound`]. See "Clip speed" in the stage 2 spec and plan,
//! in Open-VFX-Studio-dev (2026-12-17-effects-keyframes-speed-design, 2026-12-17-clip-speed).
use std::collections::HashSet;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use ovs_media::{ReverseOpts, detect_encoders, makes_size, reverse_range};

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
    let info = ovs_media::probe(src).await?;
    let (width, height) = (info.width.unwrap_or(256), info.height.unwrap_or(256));
    let nvenc = !alpha
        && detect_encoders()
            .await?
            .available
            .iter()
            .any(|e| e == "h264_nvenc")
        && makes_size("h264_nvenc", width, height).await;
    let (encoder, quality): (&str, &[&str]) = if nvenc {
        (
            "h264_nvenc",
            &["-preset", "p5", "-rc", "vbr", "-cq", "16", "-b:v", "0"],
        )
    } else {
        ("utvideo", &[])
    };
    let hdr = matches!(
        crate::compose::matrix::colours(src).await,
        ovs_media::Colours::Hdr(_)
    );
    let mut parts: Vec<Vec<u8>> = vec![
        // 3: a source that changes part-way loses no frame (2 kept only those after the change).
        b"speed-reversed-3".into(),
        stamp(src)?.into(),
        format!("{}-{}", range.0, range.1).into(),
        js_num(fps).into(),
        if alpha { "alpha" } else { "opaque" }.into(),
        encoder.into(),
    ];
    if crate::compose::matrix::pictures_until(src).await.is_some() {
        // Those made before left out what comes after the last picture.
        parts.push(b"held".into());
    }
    if info.sparse {
        // Those made before have the picture after a still stretch too early.
        parts.push(b"stills".into());
    }
    if hdr || alpha {
        // Those made before kept the HDR signal, in eight bits; one with transparency was not read exactly.
        parts.push(b"709".into());
    }
    if nvenc {
        // In those made before, a last piece of a few frames stood too late: the frame before it was held.
        parts.push(b"joined".into());
    }
    let hash = sha(&parts.iter().map(Vec::as_slice).collect::<Vec<_>>());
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

/// Whether the cache holds the picture file `path`, its bytes included (a power cut may have left only its name).
async fn held_whole(path: &Path) -> io::Result<bool> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || ovs_disk::has_bytes(&path))
        .await
        .map_err(io::Error::other)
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
    Ok(held_whole(&d.dest).await?)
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
    if held_whole(&dest).await? {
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

/// The speed media in use right now (once per use): a render holds every reversed intermediate and speed sound it
/// reads from before it first looks one up until it ends. Pruning never removes a held file (as the effect cache's
/// `SpanHold`).
static HELD: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

fn held() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
    HELD.lock().unwrap_or_else(|p| p.into_inner())
}

/// Speed media files held in use (see [`HELD`]) until this is dropped.
#[derive(Debug, Default)]
pub struct MediaHold {
    held: Vec<PathBuf>,
}

impl MediaHold {
    /// Holds `path`: pruning leaves it alone from now on.
    pub fn hold(&mut self, path: &Path) {
        held().push(path.to_path_buf());
        self.held.push(path.to_path_buf());
    }
}

impl Drop for MediaHold {
    fn drop(&mut self) {
        if self.held.is_empty() {
            return;
        }
        let mut all = held();
        for p in self.held.drain(..) {
            if let Some(i) = all.iter().position(|h| *h == p) {
                all.swap_remove(i);
            }
        }
    }
}

/// Whether `path` is held in use now. Files are matched by name: a cache file's name is a hash of what it is made
/// from, so the same name is the same file however its folder is written.
#[doc(hidden)]
pub fn media_held(path: &Path) -> bool {
    is_held(&held(), path)
}

fn is_held(all: &[PathBuf], path: &Path) -> bool {
    path.file_name()
        .is_some_and(|n| all.iter().any(|h| h.file_name() == Some(n)))
}

/// A file [`prune_media_plan`] picked, with its modification time then.
#[derive(Debug, Clone)]
pub struct PickedMedia {
    path: PathBuf,
    at: SystemTime,
}

/// Deletes all but the `keep` newest finished `.ext` files in `dir` that are not in `in_use` (by file name), and of
/// those the older ones past `max_bytes` in all. A file being written, or younger than `min_age`, is left alone too,
/// and so is one held in use ([`MediaHold`]) or used since it was looked at: [`prune_media_plan`] picks,
/// [`prune_media_remove`] removes. Blocking.
pub fn prune_media(
    dir: &Path,
    ext: &str,
    keep: usize,
    max_bytes: u64,
    min_age: Duration,
    in_use: &HashSet<OsString>,
) {
    prune_media_remove(prune_media_plan(dir, ext, keep, max_bytes, min_age, in_use));
}

/// The first half of [`prune_media`]: looks at `dir` and picks the files to remove, by their times now. Blocking.
pub fn prune_media_plan(
    dir: &Path,
    ext: &str,
    keep: usize,
    max_bytes: u64,
    min_age: Duration,
    in_use: &HashSet<OsString>,
) -> Vec<PickedMedia> {
    let mut picked = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else {
        return picked;
    };
    let suffix = format!(".{ext}");
    let now = SystemTime::now();
    let name = |p: &Path| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let mut done: Vec<(SystemTime, u64, PathBuf)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = name(p);
            n.ends_with(&suffix) && !n.contains(".part")
        })
        .filter(|p| p.file_name().is_some_and(|n| !in_use.contains(n)))
        .filter_map(|p| {
            let m = std::fs::metadata(&p).ok()?;
            Some((m.modified().ok()?, m.len(), p))
        })
        .collect();
    done.sort_by_key(|d| std::cmp::Reverse(d.0));
    let mut bytes: u64 = 0;
    for (i, (at, len, p)) in done.into_iter().enumerate() {
        bytes = bytes.saturating_add(len);
        if (i >= keep || bytes > max_bytes)
            && now.duration_since(at).is_ok_and(|age| age >= min_age)
        {
            picked.push(PickedMedia { path: p, at });
        }
    }
    picked
}

/// The second half of [`prune_media`]: removes each picked file unless, at that moment, a use holds it or its
/// modification time is no longer the one picked (touched since: a render or the preview found it meanwhile). The
/// check and the removal hold the hold list's lock, so a use taking a hold waits for them. Blocking.
pub fn prune_media_remove(picked: Vec<PickedMedia>) {
    for PickedMedia { path, at } in picked {
        let all = held();
        let used = is_held(&all, &path)
            || std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .map_or(true, |t| t != at);
        if !used {
            let _ = std::fs::remove_file(&path);
        }
        drop(all);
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
