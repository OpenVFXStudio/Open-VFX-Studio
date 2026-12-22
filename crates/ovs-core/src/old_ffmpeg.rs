//! The ffmpeg that versions up to 0.1.9 downloaded into `<OVS home>/runtime/ffmpeg` (about 400 MB). The app now ships
//! its own beside `ovs`, so the old copy goes: only a copy OVS itself put there, only when no other core runs on this
//! home and nothing points at it, and only once the shipped one has run on this computer.
use std::path::{Path, PathBuf};

use ovs_media::{RunOpts, run, shipped_ffmpeg};

/// The build those versions installed, as they wrote it in `build.txt`.
const BUILD: &str = "n8.1.4-4-g49be4137df";
/// Everything their archive held. Anything else in the folder is somebody's own file.
const TOP: [&str; 5] = ["bin", "doc", "presets", "LICENSE.txt", "build.txt"];
const BIN: [&str; 3] = ["ffmpeg", "ffprobe", "ffplay"];
/// The folder under another name while it is deleted.
const LEAVING: &str = "ffmpeg.old";

fn runtime(home: &Path) -> PathBuf {
    home.join("runtime")
}

/// A folder of its own: not a link or a junction to somewhere else.
fn real_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
}

/// Whether every entry of `dir` passes `known`.
fn only(dir: &Path, known: impl Fn(&Path) -> bool) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut d| d.all(|e| e.is_ok_and(|e| known(&e.path()))))
}

fn named(p: &Path, names: &[&str]) -> bool {
    p.file_name().is_some_and(|n| names.iter().any(|k| n == *k))
}

/// Whether `<home>/runtime/ffmpeg` is the copy an earlier OVS put there, with nothing added.
fn is_ours(root: &Path) -> bool {
    real_dir(root)
        && std::fs::read_to_string(root.join("build.txt")).is_ok_and(|b| b.trim() == BUILD)
        && only(root, |p| named(p, &TOP))
        && only(&root.join("bin"), |p| {
            p.file_stem().is_some_and(|s| BIN.iter().any(|k| s == *k))
        })
}

/// Removes the old copy and says whether it did. `overrides`: the values of `OVS_FFMPEG` and `OVS_FFPROBE`; a copy one
/// of them names stays. Blocking.
///
/// All or nothing: it stays whole while one of its programs runs (an error), and it is renamed before the delete, so one
/// that is cut short is finished at the next start.
pub fn remove(home: &Path, overrides: &[PathBuf]) -> std::io::Result<bool> {
    let root = runtime(home).join("ffmpeg");
    let leaving = runtime(home).join(LEAVING);
    if real_dir(&leaving) {
        std::fs::remove_dir_all(&leaving)?;
    }
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    if !is_ours(&root) || overrides.iter().any(|o| real(o).starts_with(real(&root))) {
        return Ok(false);
    }
    // Windows gives nobody a running program's file for writing (it would let the folder be renamed, though). Opened
    // only, never changed.
    for e in std::fs::read_dir(root.join("bin"))? {
        std::fs::File::options().write(true).open(e?.path())?;
    }
    // Not flushed: a folder on its way out; whatever a power cut leaves is removed at the next start.
    std::fs::rename(&root, &leaving)?;
    std::fs::remove_dir_all(&leaving)?;
    Ok(true)
}

/// At the start of the app's core, when no other core runs on `home`: removes the old copy once the shipped ffmpeg and
/// ffprobe have both run. Failures leave it for the next start.
pub async fn remove_when_replaced(home: PathBuf) {
    let runtime = runtime(&home);
    if !runtime.join("ffmpeg").exists() && !runtime.join(LEAVING).exists() {
        return;
    }
    let Some(tools) = shipped_ffmpeg() else {
        return;
    };
    for t in &tools {
        if let Err(e) = run(t, &["-version".into()], RunOpts::default()).await {
            eprintln!("warning: the shipped {t:?} does not run, so the old ffmpeg stays: {e}");
            return;
        }
    }
    let overrides: Vec<PathBuf> = ["OVS_FFMPEG", "OVS_FFPROBE"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect();
    match tokio::task::spawn_blocking(move || remove(&home, &overrides)).await {
        Ok(Ok(true)) => eprintln!("note: removed the ffmpeg an earlier version had downloaded"),
        Ok(Err(e)) => eprintln!("warning: the old ffmpeg could not be removed yet: {e}"),
        _ => {}
    }
}
