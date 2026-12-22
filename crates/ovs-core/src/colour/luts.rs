//! The `.cube` files of a project: `luts/<name>.cube`, as a clip's `color.lut` names them.
use std::path::{Path, PathBuf};

use ovs_project::grade::{Cube, is_lut_path};
use serde_json::{Value, json};

use crate::errors::{ApiError, ApiResult};

/// The largest file read (one of 65 points a side is about 8 MB).
const MAX_BYTES: u64 = 64 * 1024 * 1024;

fn read(path: &Path, name: &str) -> Result<(Vec<u8>, Cube), String> {
    let len = std::fs::metadata(path)
        .map_err(|e| format!("{name} cannot be read: {e}"))?
        .len();
    if len > MAX_BYTES {
        return Err(format!("{name} is too large for a LUT"));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("{name} cannot be read: {e}"))?;
    let cube = Cube::parse(&String::from_utf8_lossy(&bytes)).map_err(|e| format!("{name}: {e}"))?;
    Ok((bytes, cube))
}

fn card(path: &str, cube: &Cube) -> Value {
    let mut c = json!({ "path": path, "size": cube.size });
    if let Some(t) = &cube.title {
        c["title"] = json!(t);
    }
    c
}

/// The project's LUTs by name; one that cannot be read has `error`.
pub fn list(project: &Path) -> Vec<Value> {
    let Ok(dir) = std::fs::read_dir(project.join("luts")) else {
        return vec![];
    };
    let mut names: Vec<String> = dir
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_lut_path(&format!("luts/{n}")))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
        .into_iter()
        .map(|n| {
            let path = format!("luts/{n}");
            match read(&project.join(&path), &n) {
                Ok((_, cube)) => card(&path, &cube),
                Err(e) => json!({ "path": path, "error": e }),
            }
        })
        .collect()
}

/// Copies `.cube` files into `luts/`; nothing is copied when one of them cannot be used.
pub fn import(project: &Path, from: &[PathBuf]) -> ApiResult<Vec<Value>> {
    if from.is_empty() {
        return Err(ApiError::invalid("paths names the .cube files to add"));
    }
    let mut files = vec![];
    for p in from {
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_string();
        if !p.is_absolute() || !is_lut_path(&format!("luts/{name}")) {
            return Err(ApiError::invalid(format!(
                "{} is not the full path of a .cube file",
                p.display()
            )));
        }
        let (bytes, cube) = read(p, &name).map_err(ApiError::invalid)?;
        files.push((name, bytes, cube));
    }
    files
        .into_iter()
        .map(|(name, bytes, cube)| Ok(card(&put(project, &name, &bytes)?, &cube)))
        .collect()
}

/// `bytes` in `luts/` under `name`, or `<stem>-2.cube`… when other bytes have it; the project path.
fn put(project: &Path, name: &str, bytes: &[u8]) -> ApiResult<String> {
    let dir = project.join("luts");
    if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(ApiError::invalid("the project's luts folder is a link"));
    }
    let stem = &name[..name.len() - ".cube".len()];
    for n in 1..=1000 {
        let file = if n == 1 {
            name.to_string()
        } else {
            format!("{stem}-{n}.cube")
        };
        let abs = dir.join(&file);
        match std::fs::symlink_metadata(&abs) {
            Ok(m) => {
                if m.is_file() && std::fs::read(&abs).is_ok_and(|had| had == bytes) {
                    return Ok(format!("luts/{file}"));
                }
            }
            Err(_) => {
                crate::routes::write_whole(&abs, bytes)
                    .map_err(|e| ApiError::internal(format!("cannot write luts/{file}: {e}")))?;
                return Ok(format!("luts/{file}"));
            }
        }
    }
    Err(ApiError::invalid(format!(
        "no free name for {name} in luts/"
    )))
}

pub fn points(project: &Path, path: &str) -> ApiResult<Value> {
    let cube = ovs_render::compose::grade::read_lut(project, path).map_err(ApiError::invalid)?;
    let mut out = card(path, &cube);
    out["values"] = json!(cube.values.concat());
    Ok(out)
}
