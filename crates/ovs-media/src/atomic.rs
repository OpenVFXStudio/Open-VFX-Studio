use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};

/// Removes the temp file when dropped (failure, error, or the future being cancelled mid-run).
struct TempGuard {
    path: PathBuf,
    armed: bool,
}

impl Drop for TempGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if std::fs::remove_file(&self.path).is_ok() || !self.path.exists() {
            return;
        }
        // On Windows a just-killed ffmpeg (TerminateProcess is asynchronous) may still hold the file.
        // Retry off-thread so Drop never blocks a tokio worker.
        let path = self.path.clone();
        std::thread::spawn(move || {
            for _ in 0..100 {
                std::thread::sleep(std::time::Duration::from_millis(50));
                if std::fs::remove_file(&path).is_ok() || !path.exists() {
                    return;
                }
            }
        });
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
/// renames onto `dest` on success, removes the temp file on failure or cancellation. Generic over the error type so
/// other crates (the scene renderer) can use it with their own errors.
pub async fn with_temp_output<F, Fut, E>(dest: &Path, f: F) -> std::result::Result<(), E>
where
    F: FnOnce(PathBuf) -> Fut,
    Fut: Future<Output = std::result::Result<(), E>>,
    E: From<std::io::Error>,
{
    let tmp = temp_path(dest);
    let mut guard = TempGuard {
        path: tmp.clone(),
        armed: true,
    };
    f(tmp.clone()).await?;
    tokio::fs::rename(&tmp, dest).await?;
    guard.armed = false;
    Ok(())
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
}
