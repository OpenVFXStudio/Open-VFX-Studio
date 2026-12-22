//! The copy of ffmpeg earlier versions downloaded into the OVS home goes, but only that one, whole and unused.
use std::path::{Path, PathBuf};

use ovs_core::old_ffmpeg::remove;

use crate::common::Tmp;

/// A home with the folder as 0.1.9 left it.
fn home() -> Tmp {
    let h = Tmp::new("ovs-old ffmpeg 홈-");
    let root = root(h.path());
    for d in ["bin", "doc", "presets"] {
        std::fs::create_dir_all(root.join(d)).unwrap();
    }
    for f in [
        "bin/ffmpeg.exe",
        "bin/ffprobe.exe",
        "bin/ffplay.exe",
        "doc/ffmpeg.html",
        "LICENSE.txt",
    ] {
        std::fs::write(root.join(f), "x").unwrap();
    }
    std::fs::write(root.join("build.txt"), "n8.1.4-4-g49be4137df").unwrap();
    std::fs::create_dir_all(h.path().join("runtime").join("uv")).unwrap();
    h
}

fn root(home: &Path) -> PathBuf {
    home.join("runtime").join("ffmpeg")
}

#[test]
fn the_copy_ovs_downloaded_goes_and_nothing_else() {
    let h = home();
    assert!(remove(h.path(), &[]).unwrap());
    assert!(!root(h.path()).exists());
    assert!(!h.path().join("runtime/ffmpeg.old").exists());
    assert!(h.path().join("runtime/uv").is_dir());
    assert!(!remove(h.path(), &[]).unwrap(), "nothing left to do");
}

#[test]
fn a_folder_that_is_not_only_ours_stays() {
    // No marker, another build, a file of the user's beside or among the tools.
    let h = home();
    std::fs::remove_file(root(h.path()).join("build.txt")).unwrap();
    assert!(!remove(h.path(), &[]).unwrap());
    std::fs::write(root(h.path()).join("build.txt"), "my own build").unwrap();
    assert!(!remove(h.path(), &[]).unwrap());
    for extra in ["my-notes.txt", "bin/my-tool.exe"] {
        let h = home();
        std::fs::write(root(h.path()).join(extra), "mine").unwrap();
        assert!(!remove(h.path(), &[]).unwrap(), "{extra}");
        assert!(root(h.path()).join("bin/ffmpeg.exe").is_file());
    }
}

#[test]
fn a_copy_the_user_points_ovs_at_stays() {
    let h = home();
    let own = root(h.path()).join("bin").join("ffprobe.exe");
    assert!(!remove(h.path(), &[own]).unwrap());
    assert!(root(h.path()).is_dir());
    let elsewhere = h.path().join("ffmpeg.exe");
    assert!(remove(h.path(), &[elsewhere]).unwrap());
}

#[test]
fn a_delete_that_was_cut_short_is_finished() {
    let h = home();
    std::fs::rename(root(h.path()), h.path().join("runtime/ffmpeg.old")).unwrap();
    remove(h.path(), &[]).unwrap();
    assert!(!h.path().join("runtime/ffmpeg.old").exists());
}

/// A program running from the folder (another OVS, a render): Windows keeps the folder, whole.
#[cfg(windows)]
#[test]
fn a_copy_in_use_stays_whole() {
    let h = home();
    let exe = root(h.path()).join("bin").join("ffmpeg.exe");
    let sys = std::env::var("SystemRoot").unwrap();
    std::fs::copy(Path::new(&sys).join("System32/ping.exe"), &exe).unwrap();
    let mut child = std::process::Command::new(&exe)
        .args(["-n", "30", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let got = remove(h.path(), &[]);
    let whole = ["bin/ffmpeg.exe", "bin/ffprobe.exe", "LICENSE.txt"]
        .iter()
        .all(|f| root(h.path()).join(f).is_file());
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(got.is_err(), "{got:?}");
    assert!(whole, "all of it is still there");
    assert!(remove(h.path(), &[]).unwrap(), "free again: it goes");
}
