//! What the uninstaller asks `ovs models-folder`: where the models are, and to delete them if the person says so. By
//! the rules of a move ([`super::folder_move`]): only files OVS put there, never through a link, the rest named.
use std::io;
use std::path::{Path, PathBuf};

use super::folder::{self, Layout};
use super::folder_move::{self, Deleted, Left};

/// What agents and OVS wrote about models, in `<home>/models`.
const WRITTEN: &[&str] = &["agent", "families", "guides", "recipes"];

/// Each folder with downloaded models and the bytes in it: the one in use, and what a move left.
pub fn found(home: &Path) -> Vec<(PathBuf, u64)> {
    let mut at: Vec<Option<PathBuf>> = Vec::new();
    let place = folder::place(home);
    if place.there() {
        at.push(place.folder().map(Path::to_path_buf));
    }
    match folder_move::left(home) {
        Left::Nothing => {}
        Left::Old(j) => at.push(j.from),
        Left::Copy(j) => at.push(j.to),
    }
    at.into_iter()
        .filter_map(|f| {
            let l = f.as_deref().map_or_else(|| Layout::usual(home), Layout::at);
            // Not readable (a link made by hand): named, its size not known.
            let bytes = match folder_move::scan(&l) {
                Ok(found) if found.bytes() == 0 => return None,
                Ok(found) => found.bytes(),
                Err(_) => 0,
            };
            Some((f.unwrap_or_else(|| home.join("models")), bytes))
        })
        .collect()
}

/// Deletes them, the models' Python and what was written about them. `Ok(None)`: something uses the models now.
pub fn delete_all(home: &Path) -> io::Result<Option<Deleted>> {
    let Some(alone) = folder::alone(home)? else {
        return Ok(None);
    };
    let mut all = Deleted::default();
    let mut add = |d: Deleted| {
        all.files += d.files;
        all.bytes += d.bytes;
        all.kept.extend(d.kept);
    };
    if let Some(d) = folder_move::delete_left(home, &alone) {
        add(d);
    }
    if folder::place(home).there() {
        add(folder_move::delete_in_use(home, &alone));
    }
    let models = home.join("models");
    let real = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
    if real(&models) {
        for n in WRITTEN {
            let _ = std::fs::remove_dir_all(models.join(n));
        }
        let _ = std::fs::remove_file(models.join("speed.json"));
        let _ = std::fs::remove_dir(&models);
    }
    let envs = home.join("envs");
    if real(&envs) && std::fs::remove_dir_all(&envs).is_err() {
        all.kept.push(envs);
    }
    all.kept.sort();
    all.kept.dedup();
    Ok(Some(all))
}

/// Writes `lines` for NSIS (`FileReadUTF16LE`).
pub fn say(file: &Path, lines: &[String]) -> io::Result<()> {
    let text = lines.join("\r\n");
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    // Not flushed: the uninstaller reads it at once and throws it away.
    std::fs::write(file, bytes)
}
