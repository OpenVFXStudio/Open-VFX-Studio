//! Who made a program: checks a file's Authenticode signature with Windows' own check and names the organisation the
//! signer's certificate was issued to. The core asks before it starts a program that will use the person's account
//! (Claude Code, Codex).
//!
//! It fails closed. Only a file Windows calls signed, unchanged and trusted gets a publisher; every error, every answer
//! this crate does not know and every other system is a [`Refusal`].
//!
//! As the one crate that may call Windows, it also reads text in Windows' old code pages ([`decode`]).
use std::fmt;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(windows)]
mod windows;

/// Why a file has no verified publisher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// It cannot be read (missing, no access, or being written by another program).
    Unreadable(String),
    /// It carries no signature.
    Unsigned,
    /// It has a signature Windows does not accept: the file was changed, or the certificate is not trusted. The code is
    /// Windows' own.
    NotValid(u32),
    /// The signature is accepted, but its certificate names no organisation.
    Nameless,
    /// The file moved while it was being checked.
    Moved,
    /// This system has no check (only Windows does, for now).
    Unsupported,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Unreadable(e) => write!(f, "the file could not be read: {e}"),
            Refusal::Unsigned => f.write_str("the file is not signed"),
            Refusal::NotValid(code) => write!(f, "its signature is not valid (0x{code:08X})"),
            Refusal::Nameless => f.write_str("its signature names no organisation"),
            Refusal::Moved => f.write_str("the file moved while it was being checked"),
            Refusal::Unsupported => {
                f.write_str("who made a program can't be checked on this system yet")
            }
        }
    }
}

impl std::error::Error for Refusal {}

/// A checked file. While this value lives the file is held open: on Windows nobody can write, replace, rename or delete
/// it, or rename a folder above it. Start the program, then drop this.
#[derive(Debug)]
pub struct Checked {
    /// The file that was checked, with every link on the way resolved. Start this path, not the one asked about.
    pub path: PathBuf,
    /// The organisation (`O`) in the signer's certificate, exactly as written there.
    pub publisher: String,
    _held: File,
}

/// Checks `path` and names its publisher. Blocking: it reads the whole file. Never uses the network.
pub fn check(path: &Path) -> Result<Checked, Refusal> {
    let unreadable = |e: io::Error| Refusal::Unreadable(e.to_string());
    let real = std::fs::canonicalize(path).map_err(unreadable)?;
    let held = open_held(&real).map_err(unreadable)?;
    // From here on the file and the folders above it stay as they are. A folder swapped for a link between the two
    // lines above shows now.
    if std::fs::canonicalize(&real).map_err(unreadable)? != real {
        return Err(Refusal::Moved);
    }
    let publisher = publisher_of(&real, &held)?;
    Ok(Checked {
        path: real,
        publisher,
        _held: held,
    })
}

/// Opened for reading; others may read (and start) it, not write or delete it.
#[cfg(windows)]
fn open_held(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
}

#[cfg(not(windows))]
fn open_held(path: &Path) -> io::Result<File> {
    File::open(path)
}

#[cfg(windows)]
fn publisher_of(path: &Path, held: &File) -> Result<String, Refusal> {
    windows::publisher_of(path, held)
}

#[cfg(not(windows))]
fn publisher_of(_path: &Path, _held: &File) -> Result<String, Refusal> {
    Err(Refusal::Unsupported)
}

/// `bytes` read with one of Windows' code pages (949 Korean, 932 Japanese, ...). None when some of them are no letters
/// there, for a code page Windows does not have, and on every other system.
#[cfg(windows)]
pub fn decode(code_page: u32, bytes: &[u8]) -> Option<String> {
    windows::decode(code_page, bytes)
}

#[cfg(not(windows))]
pub fn decode(_code_page: u32, _bytes: &[u8]) -> Option<String> {
    None
}
