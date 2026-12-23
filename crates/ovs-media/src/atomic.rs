use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Removes the temp file when dropped (failure, error, or the future being cancelled mid-run).
pub(crate) struct TempGuard {
    path: PathBuf,
    armed: bool,
}

impl TempGuard {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        remove_soon(self.path.clone(), |p| std::fs::remove_file(p), LATE);
    }
}

/// For how many tries (two seconds) a temp file that is not there is looked for: an ffmpeg killed while it was opening
/// its output can still make it. Not for folders, whose name a next try of the same job may take.
const LATE: u32 = 40;

/// Removes `path` now, or, when that fails, keeps trying off-thread, for ten minutes: on Windows a just-killed ffmpeg
/// (TerminateProcess is asynchronous) still holds its file until it is gone, and one that was using a busy GPU goes only
/// when the driver is done with it (more than twenty seconds were seen). Every 50 ms at first, every 2 s after ten
/// seconds. Off-thread so a Drop never blocks a tokio worker. A path that is not there counts as removed after `late`
/// tries.
fn remove_soon(path: PathBuf, remove: fn(&Path) -> std::io::Result<()>, late: u32) {
    if remove(&path).is_ok() || late == 0 && !path.exists() {
        return;
    }
    std::thread::spawn(move || {
        for i in 0..500 {
            std::thread::sleep(Duration::from_millis(if i < 200 { 50 } else { 2000 }));
            if remove(&path).is_ok() || i >= late && !path.exists() {
                return;
            }
        }
    });
}

/// Removes a folder and everything in it, retrying off-thread while a just-ended program still holds a file in it.
pub fn remove_dir_soon(path: &Path) {
    remove_soon(path.to_path_buf(), |p| std::fs::remove_dir_all(p), 0);
}

/// A work folder removed with everything in it when dropped (done, failed, or the future dropped or cancelled
/// mid-run), retrying while a killed ffmpeg still holds a file in it. Not once it is kept ([`TempDir::keep`]).
#[derive(Debug)]
pub struct TempDir {
    path: PathBuf,
    kept: bool,
}

impl TempDir {
    /// Makes a fresh folder `<parent>/.<prefix>-<pid>-<random>` (and `parent` if needed).
    pub async fn new_in(parent: &Path, prefix: &str) -> std::io::Result<TempDir> {
        let p = parent.join(format!(
            ".{prefix}-{}-{:08x}",
            std::process::id(),
            fastrand::u32(..)
        ));
        // Not awaited: given up in between, the folder would be there with nobody to remove it.
        TempDir::at(p)
    }

    /// The folder `path` itself (made if needed): a job's folder in a project, whose files count only once the job
    /// has them all.
    pub fn at(path: PathBuf) -> std::io::Result<TempDir> {
        std::fs::create_dir_all(&path)?;
        Ok(TempDir { path, kept: false })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// What is in the folder is a result now: it stays.
    pub fn keep(&mut self) {
        self.kept = true;
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if !self.kept {
            remove_dir_soon(&self.path);
        }
    }
}

fn temp_path(dest: &Path) -> PathBuf {
    let stem = dest.with_extension("");
    let ext = dest.extension();
    // Unique per call: two writers of the same dest in one process must not share a temp file.
    let mut name: OsString = stem.into_os_string();
    name.push(format!(
        ".part-{}-{:08x}",
        std::process::id(),
        fastrand::u32(..)
    ));
    if let Some(e) = ext {
        name.push(".");
        name.push(e);
    }
    PathBuf::from(name)
}

/// Runs `f` with a temp path beside `dest` (same extension, so ffmpeg infers the format);
/// on success flushes it to the disk and renames it onto `dest` (so a power cut never leaves `dest` full of zeros:
/// [`ovs_disk`]), removes the temp file on failure or cancellation. Generic over the error type so
/// other crates (the scene renderer) can use it with their own errors.
pub async fn with_temp_output<F, Fut, T, E>(dest: &Path, f: F) -> std::result::Result<T, E>
where
    F: FnOnce(PathBuf) -> Fut,
    Fut: Future<Output = std::result::Result<T, E>>,
    E: From<std::io::Error>,
{
    let tmp = temp_path(dest);
    let mut guard = TempGuard::new(tmp.clone());
    let made = f(tmp.clone()).await?;
    let (from, to) = (tmp, dest.to_path_buf());
    tokio::task::spawn_blocking(move || ovs_disk::publish(&from, &to))
        .await
        .map_err(std::io::Error::other)??;
    guard.armed = false;
    Ok(made)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_path_keeps_extension_and_dir() {
        let t = temp_path(Path::new("a/b/clip proxy.mp4"));
        let n = t.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            n.starts_with("clip proxy.part-") && n.ends_with(".mp4"),
            "{n}"
        );
        assert_eq!(t.parent(), Some(Path::new("a/b")));
    }

    /// An ffmpeg killed while it opens its output can make the file after it was looked for: it goes all the same.
    #[test]
    fn a_temp_file_made_just_after_the_cancel_goes_too() {
        let file = std::env::temp_dir().join(format!("ovs-late-{:08x}.part", fastrand::u32(..)));
        drop(TempGuard::new(file.clone()));
        std::thread::sleep(Duration::from_millis(120));
        std::fs::write(&file, "late").unwrap();
        for _ in 0..100 {
            if !file.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{} is left behind", file.display());
    }

    /// Nobody waits any more just when the folder is being made: it goes too.
    #[tokio::test]
    async fn a_work_folder_given_up_while_it_is_made_goes_too() {
        let parent = std::env::temp_dir().join(format!("ovs-given-up-{:08x}", fastrand::u32(..)));
        tokio::select! {
            biased;
            _ = TempDir::new_in(&parent, "work") => {}
            _ = std::future::ready(()) => {}
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        let left = || std::fs::read_dir(&parent).unwrap().count();
        for _ in 0..40 {
            if left() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let stayed = left();
        std::fs::remove_dir_all(&parent).unwrap();
        assert_eq!(stayed, 0);
    }

    /// What an encode or a render wrote is on the disk before it gets its name; when it cannot be, there is no file.
    #[tokio::test]
    async fn an_output_is_flushed_before_it_gets_its_name() {
        let dir = std::env::temp_dir().join(format!("ovs-output 출력 {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let w = ovs_disk::watch::Watch::below(&dir);
        let (good, bad) = (dir.join("video.mp4"), dir.join("bad.mp4"));
        let write = |tmp: PathBuf| async move { std::fs::write(tmp, "film") };
        with_temp_output(&good, write).await.unwrap();
        assert!(w.flushed_then_renamed(&good), "{:?}", w.steps());
        w.fail_flushes(|_| true);
        assert!(with_temp_output(&bad, write).await.is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file in the folder is still held when the folder is dropped (as a killed ffmpeg holds its output for a
    /// moment on Windows): the folder goes once the file is let go.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_temp_dir_goes_once_a_held_file_is_let_go() {
        use std::os::windows::fs::OpenOptionsExt;
        let parent = std::env::temp_dir().join(format!("ovs-tempdir-{}", std::process::id()));
        let d = TempDir::new_in(&parent, "작업 폴더").await.unwrap();
        let path = d.path().to_path_buf();
        assert!(
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(".작업 폴더-")
        );
        // No sharing at all: nothing can delete it while this handle is open.
        let held = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(0)
            .open(path.join("piece.mkv"))
            .unwrap();
        drop(d);
        assert!(path.exists(), "the held file keeps the folder for now");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        drop(held);
        for _ in 0..100 {
            if !path.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(!path.exists(), "the folder is still there");
        let _ = std::fs::remove_dir_all(&parent);
    }
}
