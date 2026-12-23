//! What the uninstaller asks `ovs models-folder`: where the models are, and to delete them if the person says so. By
//! the rules of a move ([`super::folder_move`]): only files OVS put there, never through a link, the rest named.
//!
//! Two questions. The first is about what was downloaded, with the models' Python, which can both be fetched again.
//! What an agent made here, and add-ons made from the person's own files, cannot: they stay unless the person says yes
//! to that too ([`made`]).
use std::io;
use std::path::{Path, PathBuf};

use super::folder::{self, Layout};
use super::folder_move::{self, Deleted, Left};

/// What an agent made for models, in `<home>/models`: models, families, how to prompt them.
const MADE: &[&str] = &["agent", "families", "guides"];
/// And the recipes OVS wrote with them.
const RECIPES: &str = "recipes";

/// Each folder with downloaded models and the bytes in it: the one in use, and what a move left. None while the one in
/// use is not there: then nothing is deleted ([`out_of_reach`]).
pub fn found(home: &Path) -> Vec<(PathBuf, u64)> {
    let place = folder::place(home);
    if !place.there() {
        return Vec::new();
    }
    let mut at: Vec<Option<PathBuf>> = vec![place.folder().map(Path::to_path_buf)];
    let left = folder_move::left(home);
    let there = left.there(home);
    match left {
        Left::Old(j) if there => at.push(j.from),
        Left::Copy(j) if there => at.push(j.to),
        _ => {}
    }
    at.into_iter()
        .filter_map(|f| {
            let l = f.as_deref().map_or_else(|| Layout::usual(home), Layout::at);
            // Not readable (a link made by hand): named, its size not known.
            let bytes = match folder_move::scan(&l) {
                Ok(found) => {
                    let own = folder_move::own_addons(&l);
                    let all = found.files.iter();
                    let all = all.filter(|f| !folder_move::of_own(&own, &f.rel));
                    Some(all.map(|f| f.size).sum::<u64>()).filter(|b| *b > 0)?
                }
                Err(_) => 0,
            };
            Some((f.unwrap_or_else(|| home.join("models")), bytes))
        })
        .collect()
}

/// The folders with models that cannot be deleted now: on a drive that is not there. While that is the one in use, the
/// models in the home are named too, for they may be the only ones left.
pub fn out_of_reach(home: &Path) -> Vec<PathBuf> {
    let place = folder::place(home);
    let mut out = Vec::new();
    if place.there() {
        let left = folder_move::left(home);
        let there = left.there(home);
        match left {
            Left::Old(j) if !there => out.extend(j.from),
            Left::Copy(j) if !there => out.extend(j.to),
            _ => {}
        }
    } else {
        match place.folder() {
            Some(f) => out.push(f.to_path_buf()),
            None => out.extend(folder_move::folders(home)),
        }
        let l = Layout::usual(home);
        if !folder_move::scan(&l).is_ok_and(|f| f.files.is_empty()) {
            out.push(home.join("models"));
        }
    }
    out
}

/// Deletes them and, once none is left, the models' Python. `Ok(None)`: something uses the models now.
pub fn delete_all(home: &Path) -> io::Result<Option<Deleted>> {
    let Some(alone) = folder::alone(home)? else {
        return Ok(None);
    };
    let mut all = Deleted {
        kept: out_of_reach(home),
        ..Deleted::default()
    };
    let place = folder::place(home);
    if !place.there() {
        return Ok(Some(all));
    }
    let mut add = |d: Deleted| {
        all.files += d.files;
        all.bytes += d.bytes;
        all.kept.extend(d.kept);
    };
    if let Some(d) = folder_move::delete_left(home, &alone) {
        add(d);
    }
    add(folder_move::delete_in_use(home, false, &alone));
    let models = home.join("models");
    // One that could not go may still be wanted, with its Python.
    let l = place.layout(home);
    let own = folder_move::own_addons(&l);
    let gone = |f: folder_move::Found| f.files.iter().all(|f| folder_move::of_own(&own, &f.rel));
    if folder_move::scan(&l).is_ok_and(gone) {
        let envs = home.join("envs");
        if real(&envs) && std::fs::remove_dir_all(&envs).is_err() {
            all.kept.push(envs);
        }
        if real(&models) {
            // How fast each one ran.
            for f in ["speed.json", "sound-speed.json"] {
                let _ = std::fs::remove_file(models.join(f));
            }
        }
    }
    let _ = std::fs::remove_dir(&models); // only when nothing is in it
    all.kept.sort();
    all.kept.dedup();
    Ok(Some(all))
}

/// A folder, and no link to one.
fn real(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

/// The names of what an agent made for models here, and of the add-ons made from the person's own files.
pub fn made(home: &Path) -> Vec<String> {
    let mut out = std::collections::BTreeSet::new();
    let place = folder::place(home);
    if place.there() {
        let own = folder_move::own_addons(&place.layout(home));
        // One line each.
        out.extend(
            own.into_iter()
                .map(|(_, n)| n.replace(char::is_control, " ")),
        );
    }
    for &n in MADE {
        let dir = home.join("models").join(n);
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = PathBuf::from(e.file_name());
            // A guide is `<id>.md` and `<id>.json`; an id may have points in it.
            let name = match p.extension() {
                Some(x) if n == "guides" && (x == "md" || x == "json") => p.file_stem(),
                _ => Some(p.as_os_str()),
            };
            out.extend(name.map(|n| n.to_string_lossy().into_owned()));
        }
    }
    out.into_iter().collect()
}

/// Deletes what [`made`] names, with the recipes. → what stayed; `Ok(None)`: something uses the models now.
pub fn delete_made(home: &Path) -> io::Result<Option<Vec<PathBuf>>> {
    let Some(alone) = folder::alone(home)? else {
        return Ok(None);
    };
    let models = home.join("models");
    let mut kept = Vec::new();
    let place = folder::place(home);
    if place.there() && !folder_move::own_addons(&place.layout(home)).is_empty() {
        kept = folder_move::delete_in_use(home, true, &alone).kept;
    }
    if real(&models) {
        for n in MADE.iter().chain([&RECIPES]) {
            let dir = models.join(n);
            if std::fs::symlink_metadata(&dir).is_ok()
                && (!real(&dir) || std::fs::remove_dir_all(&dir).is_err())
            {
                kept.push(dir);
            }
        }
        let _ = std::fs::remove_dir(&models);
    }
    Ok(Some(kept))
}

/// Writes `lines` for NSIS (`FileReadUTF16LE`).
pub fn say(file: &Path, lines: &[String]) -> io::Result<()> {
    let text = lines.join("\r\n");
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    // Not flushed: the uninstaller reads it at once and throws it away.
    std::fs::write(file, bytes)
}
