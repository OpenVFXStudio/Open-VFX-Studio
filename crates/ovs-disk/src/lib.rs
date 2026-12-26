//! Files that must outlive a power cut.
//!
//! Writing a file, and even renaming it into place, only reaches Windows' memory: the disk gets the bytes seconds or
//! minutes later. The file's name and length are kept apart from its bytes and arrive on their own, so a PC that loses
//! power in between comes back with the right name, the right length and only zeros inside. Every file that holds
//! someone's work is therefore flushed to the disk before it gets its name:
//! - [`write_whole`]: a text or JSON file, written beside, flushed, renamed over the old one;
//! - [`publish`]: a file or folder made under a temporary name, flushed, then renamed;
//! - [`flush`]: a file or folder another program wrote (ffmpeg, a model's engine), before anything points at it.
//!
//! All blocking: async callers use a blocking thread.
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub mod watch;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The temporary file a write of `file` goes through: beside it, `<name>.<pid>.<n>.tmp`.
fn temp_beside(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    PathBuf::from(name)
}

/// Writes `bytes` as `file`, whole or not at all: beside it (its folder made when missing), flushed to the disk, then
/// renamed over it. On an error the old file stays as it was and the temporary one goes.
pub fn write_whole(file: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    write_whole_then(file, bytes, || Ok(()))
}

/// [`write_whole`], with `before_rename` run once the temporary file is on the disk; its error stops the write.
pub fn write_whole_then(
    file: &Path,
    bytes: impl AsRef<[u8]>,
    before_rename: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let tmp = write_beside(file, bytes)?;
    let written = before_rename().and_then(|()| rename(&tmp, file));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

/// The first half of [`write_whole`]: `bytes` in a temporary file beside `file`, on the disk. The caller gives it its
/// name with [`put`], or removes it.
pub fn write_beside(file: &Path, bytes: impl AsRef<[u8]>) -> io::Result<PathBuf> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = temp_beside(file);
    let written = (|| {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        // Whoever could not read the old file cannot read the new one.
        #[cfg(unix)]
        if let Ok(old) = fs::metadata(file) {
            f.set_permissions(old.permissions())?;
        }
        f.write_all(bytes.as_ref())?;
        sync(&f, &tmp)
    })();
    match written {
        Ok(()) => Ok(tmp),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// The second half of [`write_whole`]: a file [`write_beside`] made gets its name.
pub fn put(tmp: &Path, file: &Path) -> io::Result<()> {
    rename(tmp, file)
}

/// Gives `from` (a file, or a folder with everything in it) the name `to`, once its bytes are on the disk.
pub fn publish(from: &Path, to: &Path) -> io::Result<()> {
    flush(from)?;
    rename(from, to)
}

/// Waits until the bytes of `path` are on the disk: a file, or every file in a folder (links are not followed).
/// A file that cannot be opened for writing (read-only, or held by another program) is not one being written here
/// and is left as it is.
pub fn flush(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() {
        for e in fs::read_dir(path)? {
            flush(&e?.path())?;
        }
        return Ok(());
    }
    if !meta.is_file() {
        return Ok(());
    }
    // Windows flushes only through a handle that may write.
    match OpenOptions::new().write(true).open(path) {
        Ok(f) => sync(&f, path),
        Err(e) if not_ours(&e) => Ok(()),
        Err(e) => Err(e),
    }
}

/// Whether a file made earlier still has its bytes: it is there, and neither its start nor its end (4 KB each) is only
/// zeros, as a power cut leaves a file that was not flushed. For a kind of file that never starts or ends with zeros
/// itself (a video does not; sound may end in silence).
pub fn has_bytes(path: &Path) -> bool {
    const PART: u64 = 4096;
    let ends = || -> io::Result<bool> {
        let mut f = fs::File::open(path)?;
        let len = f.metadata()?.len();
        for at in [0, len.saturating_sub(PART)] {
            let mut part = vec![];
            f.seek(SeekFrom::Start(at))?;
            (&mut f).take(PART).read_to_end(&mut part)?;
            if part.iter().all(|b| *b == 0) {
                return Ok(false);
            }
        }
        Ok(true)
    };
    ends().unwrap_or(false)
}

/// Flushes a file already open for writing; `path` is its name.
pub fn sync(f: &fs::File, path: &Path) -> io::Result<()> {
    watch::flushing(path)?;
    f.sync_all()
}

fn not_ours(e: &io::Error) -> bool {
    const SHARING_VIOLATION: i32 = 32;
    e.kind() == io::ErrorKind::PermissionDenied
        || (cfg!(windows) && e.raw_os_error() == Some(SHARING_VIOLATION))
}

/// How long a file that another program is reading is waited for.
const IN_USE: Duration = Duration::from_secs(2);

/// Windows refuses to put a file in place of one that another program has open (an ffmpeg reading the caption that two
/// frames both draw). Such a reader is done in a moment.
fn replace(from: &Path, to: &Path) -> io::Result<()> {
    let until = Instant::now() + IN_USE;
    loop {
        match fs::rename(from, to) {
            Err(e) if cfg!(windows) && not_ours(&e) && to.is_file() && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(25));
            }
            r => return r,
        }
    }
}

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    replace(from, to)?;
    watch::renamed(from, to);
    // Unix keeps a rename in the folder, which is flushed on its own; NTFS journals it. Best effort: without it a power
    // cut brings back the old file, whole.
    #[cfg(unix)]
    if let Some(dir) = to.parent()
        && let Ok(d) = fs::File::open(dir)
    {
        let _ = d.sync_all();
    }
    Ok(())
}
