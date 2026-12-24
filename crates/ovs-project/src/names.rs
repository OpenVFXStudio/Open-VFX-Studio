//! The files a project names, as the disk names them. A Mac often writes é and 한 taken apart (e + ´, ㅎ + ㅏ + ㄴ), and git,
//! a network folder or a zip may put the letters together on the way (or the other way round). They read the same, but
//! only a Mac's disk takes one for the other: elsewhere the file would be missing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use unicode_normalization::UnicodeNormalization;

use crate::schema::{Item, Project, Sequence};

struct Disk<'a> {
    project: &'a Path,
    /// What is in the folders looked at: the names with their letters together, and as the disk has them (none when
    /// two names are the same but for that: which is meant cannot be told).
    seen: HashMap<PathBuf, HashMap<String, Option<String>>>,
}

impl Disk<'_> {
    /// `path` as the disk writes it. None when it is there as it stands, is not a path inside the project, or no one
    /// file has that name.
    fn name_of(&mut self, path: &str) -> Option<String> {
        if path.is_ascii() || Path::new(path).is_absolute() || self.project.join(path).exists() {
            return None;
        }
        let mut found: Vec<String> = Vec::new();
        for part in path.split('/') {
            let folder = self.project.join(found.join("/"));
            let part = if folder.join(part).exists() {
                part.to_string()
            } else {
                let names = self.seen.entry(folder).or_insert_with_key(|f| names_in(f));
                names.get(&part.nfc().collect::<String>())?.clone()?
            };
            found.push(part);
        }
        Some(found.join("/"))
    }
}

fn names_in(folder: &Path) -> HashMap<String, Option<String>> {
    let mut names = HashMap::new();
    for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if let Ok(name) = e.file_name().into_string() {
            names
                .entry(name.nfc().collect())
                .and_modify(|n| *n = None)
                .or_insert(Some(name));
        }
    }
    names
}

/// Gives the media and the clips' colour tables the names their files have on the disk.
pub(crate) fn as_on_disk(dir: &Path, project: &mut Project, sequences: &mut [Sequence]) {
    let mut disk = Disk {
        project: dir,
        seen: HashMap::new(),
    };
    for a in project.assets.values_mut() {
        if let Some(name) = disk.name_of(&a.path) {
            a.path = name;
        }
    }
    let items = sequences.iter_mut().flat_map(|s| &mut s.tracks);
    for item in items.flat_map(|t| &mut t.items) {
        let color = match item {
            Item::Clip(i) => &mut i.color,
            Item::Adjustment(i) => &mut i.color,
            _ => continue,
        };
        if let Some(lut) = color.as_mut().and_then(|c| c.lut.as_mut())
            && let Some(name) = disk.name_of(lut)
        {
            *lut = name;
        }
    }
}
