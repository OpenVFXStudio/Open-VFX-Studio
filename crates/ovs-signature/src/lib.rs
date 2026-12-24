//! Who made a program: checks a file's signature with the system's own check (Windows: Authenticode; a Mac: Apple's
//! `codesign` and a Developer ID) and names whom the signer's certificate was issued to. The core asks before it starts a
//! program that will use the person's account (Claude Code, Codex, Antigravity).
//!
//! It fails closed. Only a file the system calls signed, unchanged and trusted gets a publisher; every error, every answer
//! this crate does not know and every other system is a [`Refusal`].
//!
//! As the one crate that may call Windows, it also reads text in Windows' old code pages ([`decode`]).
use std::fmt;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod windows;

/// Why a file has no verified publisher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// It cannot be read (missing, no access, or being written by another program).
    Unreadable(String),
    /// It carries no signature.
    Unsigned,
    /// It has a signature the system does not accept: the file was changed, or the certificate is not trusted. The code is
    /// the system's own.
    NotValid(u32),
    /// The signature is accepted, but its certificate names no organisation.
    Nameless,
    /// The file moved while it was being checked.
    Moved,
    /// This system has no check (Linux, for now).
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
/// it, or rename a folder above it. A Mac has no such hold: there the file was the same one before and after the check, so
/// start it at once. Start the program, then drop this.
#[derive(Debug)]
pub struct Checked {
    /// The file that was checked, with every link on the way resolved. Start this path, not the one asked about.
    pub path: PathBuf,
    /// The organisation in the signer's certificate, exactly as written there; on a Mac with its team, which Apple gives out
    /// once: `Anthropic PBC (Q6L2SF6YDW)`.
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
    let before = held.metadata().map_err(unreadable)?;
    let publisher = publisher_of(&real, &held)?;
    if !still_there(&real, &before).map_err(unreadable)? {
        return Err(Refusal::Moved);
    }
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

#[cfg(target_os = "macos")]
fn publisher_of(path: &Path, _held: &File) -> Result<String, Refusal> {
    mac::publisher_of(path)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn publisher_of(_path: &Path, _held: &File) -> Result<String, Refusal> {
    Err(Refusal::Unsupported)
}

/// Whether `path` is still the file it was at `before`, unchanged since. Where nothing holds a file, somebody could have put
/// another in its place while it was checked.
#[cfg(unix)]
fn still_there(path: &Path, before: &std::fs::Metadata) -> io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let of = |m: &std::fs::Metadata| (m.dev(), m.ino(), m.size(), m.ctime(), m.ctime_nsec());
    Ok(of(&std::fs::symlink_metadata(path)?) == of(before))
}

#[cfg(not(unix))]
fn still_there(_path: &Path, _before: &std::fs::Metadata) -> io::Result<bool> {
    Ok(true)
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_was_changed_or_replaced_meanwhile_is_not_the_same() {
        let d = std::env::temp_dir().join(format!("ovs-still-there-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("program");
        std::fs::write(&p, "one").unwrap();
        let held = open_held(&p).unwrap();
        let before = held.metadata().unwrap();
        assert!(still_there(&p, &before).unwrap());
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&p, "two").unwrap();
        assert!(!still_there(&p, &before).unwrap(), "written over");
        let before = held.metadata().unwrap();
        std::fs::write(d.join("other"), "two").unwrap();
        std::fs::rename(d.join("other"), &p).unwrap();
        assert!(!still_there(&p, &before).unwrap(), "replaced");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
