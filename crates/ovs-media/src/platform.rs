//! Small OS helpers shared by every crate that launches tools or compares paths (ovs-media, ovs-render, ovs-core,
//! ovs). They live here because ovs-media is the lowest crate in the graph that already spawns processes and resolves
//! tool paths, so every caller can depend on it without a new edge.
use std::path::{Path, PathBuf};

/// Windows `CREATE_NO_WINDOW` process creation flag: a console child gets a hidden console instead of a window.
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Drops the Windows verbatim prefix that `canonicalize` adds, so canonical paths compare with (and print as) plain
/// ones: `\\?\C:\x` → `C:\x`, `\\?\UNC\server\share\x` → `\\server\share\x`. Any other verbatim form (a volume GUID,
/// `GLOBALROOT`) has no plain spelling and is returned unchanged, as is every path on other platforms.
pub fn strip_verbatim(p: PathBuf) -> PathBuf {
    if cfg!(windows)
        && let Some(s) = p.to_str()
        && let Some(rest) = s.strip_prefix(r"\\?\")
    {
        if let Some(unc) = rest.strip_prefix(r"UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        if rest.as_bytes().get(1) == Some(&b':') {
            return PathBuf::from(rest);
        }
    }
    p
}

/// The OVS workspace at or above `start`: the first ancestor holding `pnpm-workspace.yaml`. Callers pass the running
/// executable's folder (never the working directory), so a release build started from an untrusted folder cannot be
/// pointed at planted files. Blocking (file probes).
pub fn workspace_root_from(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .find(|d| d.join("pnpm-workspace.yaml").is_file())
        .map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn strip_verbatim_handles_drive_unc_and_other_forms() {
        let s = |x: &str| strip_verbatim(PathBuf::from(x));
        assert_eq!(s(r"\\?\C:\a b\c"), PathBuf::from(r"C:\a b\c"));
        assert_eq!(
            s(r"\\?\UNC\server\share\dir\f.mp4"),
            PathBuf::from(r"\\server\share\dir\f.mp4")
        );
        assert_eq!(s(r"\\?\UNC\server\share"), PathBuf::from(r"\\server\share"));
        assert_eq!(
            s(r"\\?\Volume{0000}\x"),
            PathBuf::from(r"\\?\Volume{0000}\x")
        );
        assert_eq!(s(r"C:\plain"), PathBuf::from(r"C:\plain"));
        assert_eq!(s(r"\\server\share"), PathBuf::from(r"\\server\share"));
    }

    #[cfg(not(windows))]
    #[test]
    fn strip_verbatim_leaves_paths_alone_off_windows() {
        let p = PathBuf::from(r"\\?\C:\x");
        assert_eq!(strip_verbatim(p.clone()), p);
    }

    #[test]
    fn workspace_root_from_finds_the_nearest_marker() {
        let base = std::env::temp_dir().join(format!("ovs-ws-{}", fastrand::u64(..)));
        let deep = base.join("ws").join("target").join("debug");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(base.join("ws").join("pnpm-workspace.yaml"), "").unwrap();
        assert_eq!(workspace_root_from(&deep), Some(base.join("ws")));
        assert_eq!(workspace_root_from(&base.join("ws")), Some(base.join("ws")));
        let _ = std::fs::remove_dir_all(&base);
    }
}
