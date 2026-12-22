//! Folders of the media library, inside the project and not on disk (pro editor stage 6; the TS twin: bins.ts). They are
//! kept beside the assets (`project.bins`), not on them, so a project without folders is written as before.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::schema::{Issues, Schema, join};

/// The longest name of a folder.
pub const BIN_NAME_MAX: usize = 60;

/// A file is in one folder at most. An id the project has no file for is kept: undoing its removal brings it back here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bin {
    pub id: String,
    pub name: String,
    pub assets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinName {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinPut {
    pub asset: String,
    /// `None`: in no folder.
    #[serde(deserialize_with = "Option::deserialize")]
    pub bin: Option<String>,
}

/// One change of the folders, applied in this order: `removed` go (their files are in no folder then), `bins` are made or
/// renamed, `put` moves files to a folder or to none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinEdit {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bins: Vec<BinName>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub put: Vec<BinPut>,
}

fn check_name(is: &mut Issues, name: &str, path: &str) {
    // As JavaScript counts them.
    let n = name.encode_utf16().count();
    is.check(
        n >= 1,
        &join(path, "name"),
        "String must contain at least 1 character(s)",
    );
    is.check(
        n <= BIN_NAME_MAX,
        &join(path, "name"),
        "String must contain at most 60 character(s)",
    );
}

impl Schema for Bin {
    fn check(&self, is: &mut Issues, path: &str) {
        is.id(&self.id, &join(path, "id"));
        check_name(is, &self.name, path);
        for (i, a) in self.assets.iter().enumerate() {
            is.id(a, &join(path, &format!("assets.{i}")));
        }
    }
}

impl Schema for BinEdit {
    fn check(&self, is: &mut Issues, path: &str) {
        for (i, id) in self.removed.iter().enumerate() {
            is.id(id, &join(path, &format!("removed.{i}")));
        }
        for (i, b) in self.bins.iter().enumerate() {
            is.id(&b.id, &join(path, &format!("bins.{i}.id")));
            check_name(is, &b.name, &join(path, &format!("bins.{i}")));
        }
        for (i, p) in self.put.iter().enumerate() {
            is.id(&p.asset, &join(path, &format!("put.{i}.asset")));
            if let Some(b) = &p.bin {
                is.id(b, &join(path, &format!("put.{i}.bin")));
            }
        }
    }
}

/// `bins` after `edit`, folders and their files in the order of their ids so that undo restores them exactly, and the
/// edit that takes it back (empty when nothing changed). `Err`: a folder in `put` that is not there.
pub fn edit_bins(bins: &[Bin], edit: &BinEdit) -> Result<(Vec<Bin>, BinEdit), String> {
    let was_names: BTreeMap<String, String> = bins
        .iter()
        .map(|b| (b.id.clone(), b.name.clone()))
        .collect();
    let was_at: BTreeMap<String, String> = bins
        .iter()
        .flat_map(|b| b.assets.iter().map(|a| (a.clone(), b.id.clone())))
        .collect();
    let (mut names, mut at) = (was_names.clone(), was_at.clone());
    for id in &edit.removed {
        names.remove(id);
        at.retain(|_, b| b != id);
    }
    for b in &edit.bins {
        names.insert(b.id.clone(), b.name.clone());
    }
    for p in &edit.put {
        match &p.bin {
            None => {
                at.remove(&p.asset);
            }
            Some(b) if !names.contains_key(b) => return Err(b.clone()),
            Some(b) => {
                at.insert(p.asset.clone(), b.clone());
            }
        }
    }
    let next = names
        .iter()
        .map(|(id, name)| Bin {
            id: id.clone(),
            name: name.clone(),
            assets: at
                .iter()
                .filter(|(_, b)| *b == id)
                .map(|(a, _)| a.clone())
                .collect(),
        })
        .collect();
    let moved: BTreeSet<&String> = was_at.keys().chain(at.keys()).collect();
    let back = BinEdit {
        removed: names
            .keys()
            .filter(|id| !was_names.contains_key(*id))
            .cloned()
            .collect(),
        bins: was_names
            .iter()
            .filter(|(id, n)| names.get(*id) != Some(n))
            .map(|(id, name)| BinName {
                id: id.clone(),
                name: name.clone(),
            })
            .collect(),
        put: moved
            .into_iter()
            .filter(|a| was_at.get(*a) != at.get(*a))
            .map(|a| BinPut {
                asset: a.clone(),
                bin: was_at.get(a).cloned(),
            })
            .collect(),
    };
    Ok((next, back))
}
