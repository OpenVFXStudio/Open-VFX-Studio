//! Work that must not be noticed: what is made while nobody asked for it (the pictures of the recent projects). It runs
//! as any other, but what it keeps for itself goes to a folder of its own and not into the project it looks at, and the
//! programs it starts get only the processor time that nothing else wants.
use std::future::Future;
use std::path::{Path, PathBuf};

tokio::task_local! {
    static CACHE: PathBuf;
}

/// Does `work` aside: [`cache_of`] every project is `cache`, and the programs started in it have the lowest priority. Only
/// within this task: a part that `work` gives to another task or thread is not aside.
pub async fn aside<F: Future>(cache: PathBuf, work: F) -> F::Output {
    CACHE.scope(cache, work).await
}

/// Where a render keeps what it makes for the project in `project_dir`: the project's `cache` folder, or the folder given
/// to [`aside`]. Ask before the work goes to another thread.
pub fn cache_of(project_dir: &Path) -> PathBuf {
    CACHE
        .try_with(Clone::clone)
        .unwrap_or_else(|_| project_dir.join("cache"))
}

/// The creation flags of a program that shows no window, of the lowest priority within [`aside`]. What it starts itself
/// takes its priority over.
#[cfg(windows)]
pub fn quiet_flags() -> u32 {
    /// Windows `IDLE_PRIORITY_CLASS`.
    const IDLE: u32 = 0x40;
    match CACHE.try_with(|_| ()) {
        Ok(()) => crate::platform::CREATE_NO_WINDOW | IDLE,
        Err(_) => crate::platform::CREATE_NO_WINDOW,
    }
}

/// As [`quiet_flags`], for a program that runs already.
#[cfg(not(windows))]
pub(crate) fn hold_back(pid: u32) {
    if CACHE.try_with(|_| ()).is_ok() {
        let _ = std::process::Command::new("renice")
            .args(["-n", "19", "-p", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}
