//! Whether the open project's edits have reached its folder. Each edit is saved by itself a moment after it is made
//! (service.rs `flush`); a save that fails keeps the edits in memory, says why (the `save` event, `GET /api/project`,
//! `GET /api/work`) and is tried again until one works.
use std::io::ErrorKind;
use std::path::Path;

use ovs_project::StoreError;
use serde::Serialize;

/// Why the last save failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SaveProblem {
    pub code: SaveProblemCode,
    /// The technical text, for the log.
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SaveProblemCode {
    DiskFull,
    /// OVS may not write there, or another program holds the file.
    NoAccess,
    /// The project's folder is not there: moved, deleted, or its drive unplugged.
    FolderGone,
    Other,
}

impl SaveProblem {
    pub fn of(dir: &Path, e: &StoreError) -> SaveProblem {
        let kind = match e {
            StoreError::Io { source, .. } => Some(source.kind()),
            _ => None,
        };
        let code = match kind {
            _ if !dir.is_dir() => SaveProblemCode::FolderGone,
            Some(ErrorKind::StorageFull | ErrorKind::QuotaExceeded) => SaveProblemCode::DiskFull,
            Some(
                ErrorKind::PermissionDenied
                | ErrorKind::ReadOnlyFilesystem
                | ErrorKind::ResourceBusy,
            ) => SaveProblemCode::NoAccess,
            _ if in_use(e) => SaveProblemCode::NoAccess,
            _ => SaveProblemCode::Other,
        };
        SaveProblem {
            code,
            message: e.to_string(),
        }
    }
}

/// Another program holds the file (Windows' sharing and lock violations).
fn in_use(e: &StoreError) -> bool {
    let StoreError::Io { source, .. } = e else {
        return false;
    };
    cfg!(windows) && matches!(source.raw_os_error(), Some(32 | 33))
}

/// The folder of the open project, before it is written to: a save makes the folders it needs, and would else start a
/// new one with a part of the project where the old one was.
pub(crate) fn folder_there(dir: &Path) -> Result<(), StoreError> {
    if dir.is_dir() {
        return Ok(());
    }
    Err(StoreError::Io {
        path: dir.to_path_buf(),
        source: std::io::Error::new(
            ErrorKind::NotFound,
            "the project's folder is not there (os error 3)",
        ),
    })
}

/// `GET /api/project`: the newest revision that is on the disk, and why the last save failed when it did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Saved {
    pub saved_rev: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub save_problem: Option<SaveProblem>,
}
