//! Moving the downloads to another folder ([`super::folder`]) so that no step can lose one.
//!
//! Copy, read back from the disk, compare, and only when every file is there and the same write the one note that says
//! where they are. Stopped before that note, by anything, OVS goes on with the folder it had; nothing in it was touched.
//! The old folder is deleted by [`delete_old`], when the person says so.
//!
//! **No file is deleted here unless an equal one is in the folder that is in use at that moment** ([`equal`]). That one
//! rule stands for every deletion of a move, whatever the notes say; what does not pass it stays and is named. Each
//! folder is known by the id in its mark and the home that uses it, not by its path: another disk may have the letter
//! now, and another OVS may use the folder by now. And one whose mark says that it is whole is never a stopped copy.
//!
//! `<home>/models-move.json` ([`Journal`]) is written before the first copy: what a stopped move left can be gone on
//! with or deleted, also by the next OVS. Which of the two folders it speaks of as "left" follows from where the
//! downloads are now ([`left`]), so there is no state that a crash could leave wrong.
//!
//! No link is followed. One that leads out of the folder stops the move before it begins; files that are not OVS's are
//! neither copied nor deleted, and are named.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{File, Metadata};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::folder::{self, Alone, InUse, Layout, MARK, Mark, Note, Place};
use super::{checked, kept};

const JOURNAL: &str = "models-move.json";
/// A file being copied.
pub(super) const PART: &str = ".ovs-part";
/// A file that was in the way of a copy and is not the same, with a number after it: it may be the better of the two.
const ASIDE: &str = ".ovs-aside";
const BUFFER: usize = 8 << 20;

/// One file: its path in a [`Layout`] (`hf/hub/…`), its size and when it was last written.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Item {
    pub rel: String,
    pub size: u64,
    /// Nanoseconds since 1970.
    pub at: u64,
}

/// A link inside the folder (the Hugging Face cache makes them where Windows allows it) and what it leads to: a file, or
/// another link ([`Ends`]).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Link {
    pub rel: String,
    pub to: String,
}

/// The file at the end of each link. A snapshot's leads to one in the repository's `blobs`, and that one, of a model OVS
/// 0.2.0 installed, to the file in the store beside the repositories (`hub/blobs`).
struct Ends<'a>(HashMap<&'a str, &'a str>);

impl<'a> Ends<'a> {
    fn of(links: &'a [Link]) -> Self {
        let to = links.iter().map(|l| (l.rel.as_str(), l.to.as_str()));
        Ends(to.collect())
    }

    /// `None`: links that lead to each other.
    fn end(&self, l: &'a Link) -> Option<&'a str> {
        let mut to = l.to.as_str();
        for _ in 0..8 {
            match self.0.get(to) {
                Some(next) => to = next,
                None => return Some(to),
            }
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Journal {
    pub id: String,
    /// `None`: the usual place.
    pub from: Option<PathBuf>,
    /// The id in the mark of `from`; the one of `to` is `id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_id: Option<String>,
    pub to: Option<PathBuf>,
    pub files: Vec<Item>,
    pub links: Vec<Link>,
    /// The new place takes no links: what a link leads to is written in its place.
    pub flat: bool,
    /// What earlier tries wrote of files that are gone from the folder in use since: it stays ([`Move::clear_way`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stay: Vec<String>,
    /// Every file is there and the same; written just before the switch. The usual place has no mark that says it.
    #[serde(default)]
    pub done: bool,
    /// Why it stopped ([`Stop::code`]); absent when OVS ended in the middle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The file it stopped at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<PathBuf>,
}

/// One file to write: `from` (in the old place) as `to` (in the new one).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Copy {
    from: String,
    to: String,
    size: u64,
    at: u64,
}

impl Journal {
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// The folder the files were in is there, is that one, and is still of this home.
    fn old_there(&self, home: &Path) -> bool {
        self.from.as_deref().is_none_or(|f| {
            folder::mark_of(f).is_some_and(|m| Some(m.id) == self.from_id && m.home == home)
        })
    }

    /// The folder with what a stopped move copied is there, is that one, and is still of this home.
    fn copy_there(&self, home: &Path) -> bool {
        self.to.as_deref().is_none_or(|f| {
            folder::mark_of(f).is_some_and(|m| m.id == self.id && !m.whole && m.home == home)
        })
    }

    /// Every file to write, what says that a model is installed last: of a stopped move no half one looks whole.
    fn copies(&self) -> Vec<Copy> {
        let mut all = self.written();
        all.sort_by_cached_key(|c| (says_installed(&c.to), c.to.clone()));
        all
    }

    fn written(&self) -> Vec<Copy> {
        let one = |f: &Item, to: &str| Copy {
            from: f.rel.clone(),
            to: to.to_string(),
            size: f.size,
            at: f.at,
        };
        if !self.flat {
            return self.files.iter().map(|f| one(f, &f.rel)).collect();
        }
        let ends = Ends::of(&self.links);
        let linked: HashSet<&str> = self.links.iter().filter_map(|l| ends.end(l)).collect();
        // Another link leads through it: the file is written where that one is.
        let through: HashSet<&str> = self.links.iter().map(|l| l.to.as_str()).collect();
        let mut out: Vec<Copy> = self
            .files
            .iter()
            .filter(|f| !linked.contains(f.rel.as_str()))
            .map(|f| one(f, &f.rel))
            .collect();
        for l in &self.links {
            if through.contains(l.rel.as_str()) {
                continue;
            }
            let end = ends.end(l);
            out.extend(
                self.files
                    .iter()
                    .filter(|f| Some(f.rel.as_str()) == end)
                    .map(|f| one(f, &l.rel)),
            );
        }
        out
    }
}

fn says_installed(rel: &str) -> bool {
    // Not what is kept beside a marker, which is there before it ([`kept`]).
    rel.strip_prefix("installed/")
        .is_some_and(|n| !n.contains('/'))
        || (rel.starts_with("addons/") && rel.ends_with("/addon.json"))
}

fn layout(home: &Path, folder: Option<&Path>) -> Layout {
    folder.map_or_else(|| Layout::usual(home), Layout::at)
}

fn write_journal(home: &Path, j: &Journal) -> io::Result<()> {
    ovs_disk::write_whole(&home.join(JOURNAL), serde_json::to_vec(j)?)
}

fn drop_journal(home: &Path) -> io::Result<()> {
    match std::fs::remove_file(home.join(JOURNAL)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// What the last move left behind.
#[derive(Debug, Clone, PartialEq)]
pub enum Left {
    Nothing,
    /// It is done; the folder the downloads were in still has them.
    Old(Journal),
    /// It stopped (or is running now); the new folder has part of them.
    Copy(Journal),
}

fn read_journal(home: &Path) -> Option<Journal> {
    serde_json::from_slice(&std::fs::read(home.join(JOURNAL)).ok()?).ok()
}

pub fn left(home: &Path) -> Left {
    let Some(j) = read_journal(home) else {
        return Left::Nothing;
    };
    let place = folder::place(home);
    let (at, id) = match &place {
        // Nobody knows which of the two is in use: neither may be deleted.
        Place::Lost => return Left::Nothing,
        Place::Usual => (None, None),
        Place::Moved(n) => (Some(n.folder.as_path()), Some(&n.id)),
    };
    if at == j.to.as_deref() && id.is_none_or(|id| *id == j.id) {
        // A chosen folder says itself that it is whole (it is used only then); of the usual one the journal says it.
        return if place.there() && (id.is_some() || j.done) {
            Left::Old(j)
        } else {
            Left::Nothing
        };
    }
    let whole = |f: &Path| folder::mark_of(f).is_some_and(|m| m.whole && m.id == j.id);
    if at == j.from.as_deref()
        && id == j.from_id.as_ref()
        // It was finished, whatever became of the note since: chosen again, that folder is used as it is.
        && !j.to.as_deref().is_some_and(whole)
    {
        return Left::Copy(j);
    }
    // The person went to a third place since.
    Left::Nothing
}

impl Left {
    /// Whether the folder it speaks of is there now, and still of `home`. While it is not, nothing is done to it and it
    /// stays remembered.
    pub fn there(&self, home: &Path) -> bool {
        match self {
            Left::Nothing => false,
            Left::Old(j) => j.old_there(home),
            Left::Copy(j) => j.copy_there(home),
        }
    }

    /// Whether the folder it speaks of is there and another OVS uses it by now ([`adopt`]).
    pub fn taken(&self, home: &Path) -> bool {
        let at = match self {
            Left::Nothing => None,
            Left::Old(j) => j.from.as_deref(),
            Left::Copy(j) => j.to.as_deref(),
        };
        let mark = at.and_then(folder::mark_of);
        mark.is_some_and(|m| m.home != home && m.whole)
    }
}

/// The chosen folders the last move speaks of, whichever is in use.
pub(super) fn folders(home: &Path) -> Vec<PathBuf> {
    let j = read_journal(home);
    j.into_iter()
        .flat_map(|j| [j.from, j.to])
        .flatten()
        .collect()
}

/// Forgets what the last move left; its files stay.
pub fn keep_left(home: &Path) -> io::Result<()> {
    drop_journal(home)
}

/// Back to the usual place without moving anything (the drive is not there, and the person does not wait for it). What
/// the last move left is forgotten first: it was said from the folder that is given up here. Its files stay; those a
/// stopped move had copied to the usual place are found by a download, and are no better known than in that folder
/// ([`checked`]).
pub fn go_usual(home: &Path, _alone: &Alone) -> io::Result<()> {
    drop_journal(home)?;
    folder::point(home, None)
}

/// Uses `to`, a folder that already holds OVS's downloads, without copying. When it is one the last move speaks of
/// (under a new drive letter), what that move left is still asked about.
///
/// A folder of another home gets a new id: whatever that one still remembers of it is no longer this folder.
pub fn adopt(home: &Path, to: &Path, _alone: &Alone) -> io::Result<()> {
    let mark = folder::mark_of(to)
        .filter(|m| m.whole)
        .ok_or_else(|| io::Error::other("not a folder with OVS's models"))?;
    let id = if mark.home == home {
        mark.id
    } else {
        let id = crate::jobs::random_uuid();
        folder::write_mark(
            to,
            &Mark {
                id: id.clone(),
                home: home.to_path_buf(),
                whole: true,
            },
        )?;
        id
    };
    if let Some(mut j) = read_journal(home) {
        let at = Some(to.to_path_buf());
        if j.id == id && j.to.is_some() && j.to != at {
            j.to = at;
            write_journal(home, &j)?;
        } else if j.from_id.as_ref() == Some(&id) && j.from != at {
            j.from = at;
            write_journal(home, &j)?;
        }
    }
    folder::point(
        home,
        Some(&Note {
            folder: to.to_path_buf(),
            id,
        }),
    )
}

// ---------------------------------------------------------------------------------------------------------------------
// What is there
// ---------------------------------------------------------------------------------------------------------------------

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Found {
    pub files: Vec<Item>,
    pub links: Vec<Link>,
    /// Files and folders OVS did not put there.
    pub others: Vec<PathBuf>,
}

impl Found {
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

/// Why the folder cannot be listed for a move.
#[derive(Debug, thiserror::Error)]
pub enum Unlisted {
    #[error("{} leads out of the folder with the models", .0.display())]
    Leads(PathBuf),
    #[error("{}: {}", .0.display(), .1)]
    Read(PathBuf, io::Error),
}

/// Whether OVS (or the Hugging Face library it runs) makes this name at this place.
fn ours(rel: &[&str], path: &Path, dir: bool) -> bool {
    match *rel {
        ["hf", n] => {
            if dir {
                matches!(n, "hub" | "xet" | "modules" | "assets")
            } else {
                matches!(n, ".agent_harnesses.json" | "CACHEDIR.TAG" | "version.txt")
            }
        }
        // The store of large files beside the repositories, which OVS 0.2.0 let the library fill.
        ["hf", "hub", "blobs", n] if dir => n.len() == 2 && is_hex(n),
        ["hf", "hub", "blobs", n] => n.starts_with(".huggingface-shared-blobs"),
        ["hf", "hub", "blobs", d, n] => {
            // The file, and beside it who uses it (`.refs`) and its lock.
            !dir && n.starts_with(d) && n.get(..64).is_some_and(super::release::is_sha256)
        }
        ["hf", "hub", "blobs", ..] if rel.len() > 3 => false,
        ["hf", "hub", n] if dir => {
            matches!(n, ".locks" | "blobs")
                || ["models--", "datasets--", "spaces--"]
                    .iter()
                    .any(|p| n.starts_with(p))
        }
        ["hf", "hub", n] => {
            n.starts_with("version") && n.ends_with(".txt")
                || matches!(n, ".agent_harnesses.json" | "CACHEDIR.TAG")
        }
        ["hf", "hub", repo, n] if repo != ".locks" => {
            dir && matches!(n, "blobs" | "refs" | "snapshots" | "trees" | ".no_exist")
        }
        ["files", n] => dir && super::release::is_sha256(n),
        ["files", _, _] => !dir,
        ["installed", n] if dir => kept::is_folder(n),
        ["installed", n] => unaside(n).ends_with(".json"),
        ["installed", _, n] => !dir && kept::is_file(unaside(n)),
        ["addons", ".partial"] => dir,
        ["addons", _] => {
            dir && std::fs::symlink_metadata(path.join("addon.json")).is_ok_and(|m| m.is_file())
        }
        _ => true,
    }
}

fn is_hex(n: &str) -> bool {
    n.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The name of the file that was put aside as `rel`; any other is its own.
fn unaside(rel: &str) -> &str {
    rel.split_once(ASIDE).map_or(rel, |(name, _)| name)
}

fn written_at(m: &Metadata) -> u64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos() as u64)
}

/// Lists the downloads of `l`. Follows no link.
pub fn scan(l: &Layout) -> Result<Found, Unlisted> {
    let mut found = Found::default();
    let mut links = Vec::new();
    for (name, root) in l.parts() {
        // The folder (or the one it is in: `models`) may be a link itself, made by hand to get the space elsewhere.
        for p in [above(name, root), root] {
            if std::fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink()) {
                return Err(Unlisted::Leads(p.to_path_buf()));
            }
        }
        match std::fs::symlink_metadata(root) {
            Ok(m) if m.is_dir() => walk(root, name, &mut found, &mut links)?,
            Ok(_) => found.others.push(root.to_path_buf()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(Unlisted::Read(root.to_path_buf(), e)),
        }
    }
    found.files.sort();
    let known: HashSet<&str> = found.files.iter().map(|f| f.rel.as_str()).collect();
    for (path, rel) in links {
        match inside(&path, &rel) {
            Some(to) => found.links.push(Link { rel, to }),
            None => return Err(Unlisted::Leads(path)),
        }
    }
    found.links.sort();
    let ends = Ends::of(&found.links);
    for x in &found.links {
        if !ends.end(x).is_some_and(|to| known.contains(to)) {
            return Err(Unlisted::Leads(l.of(&x.rel).unwrap_or_default()));
        }
    }
    Ok(found)
}

/// The folder around a part that is OVS's too: `models`, or the chosen folder. The add-ons are in the home itself.
fn above<'a>(name: &str, root: &'a Path) -> &'a Path {
    if name == "addons" {
        root
    } else {
        root.parent().unwrap_or(root)
    }
}

fn walk(
    dir: &Path,
    rel: &str,
    found: &mut Found,
    links: &mut Vec<(PathBuf, String)>,
) -> Result<(), Unlisted> {
    let read = |e| Unlisted::Read(dir.to_path_buf(), e);
    for e in std::fs::read_dir(dir).map_err(read)? {
        let e = e.map_err(read)?;
        let path = e.path();
        // Does not follow a link, on Windows a junction neither.
        let m = std::fs::symlink_metadata(&path).map_err(|e| Unlisted::Read(path.clone(), e))?;
        let name = e.file_name();
        let Some(name) = name.to_str().filter(|n| !n.contains(['/', '\\'])) else {
            found.others.push(path);
            continue;
        };
        let rel = format!("{rel}/{name}");
        let at: Vec<&str> = rel.split('/').collect();
        if !ours(&at, &path, m.is_dir()) {
            found.others.push(path);
        } else if m.is_symlink() {
            links.push((path, rel));
        } else if m.is_dir() {
            walk(&path, &rel, found, links)?;
        } else {
            found.files.push(Item {
                size: m.len(),
                at: written_at(&m),
                rel,
            });
        }
    }
    Ok(())
}

/// Where the link `path` (listed as `rel`) leads, as a listed path; `None` when that is outside.
fn inside(path: &Path, rel: &str) -> Option<String> {
    let to = std::fs::read_link(path).ok()?;
    let mut at: Vec<&str> = rel.split('/').collect();
    at.pop();
    for c in to.components() {
        match c {
            Component::CurDir => {}
            // Never above the part it is in (`hf`).
            Component::ParentDir if at.len() > 1 => {
                at.pop();
            }
            Component::Normal(n) => at.push(n.to_str()?),
            _ => return None,
        }
    }
    Some(at.join("/"))
}

/// The path from the folder of `rel` to `to`, both listed paths.
fn from_link(rel: &str, to: &str) -> PathBuf {
    let up = rel.split('/').count() - 1;
    let mut from = rel.split('/').take(up).peekable();
    let mut to = to.split('/').peekable();
    while let (Some(a), Some(b)) = (from.peek(), to.peek())
        && a == b
    {
        from.next();
        to.next();
    }
    from.map(|_| "..").chain(to).collect()
}

fn make_link(to: &Path, at: &Path) -> io::Result<()> {
    #[cfg(windows)]
    return std::os::windows::fs::symlink_file(to, at);
    #[cfg(not(windows))]
    return std::os::unix::fs::symlink(to, at);
}

// ---------------------------------------------------------------------------------------------------------------------
// The move
// ---------------------------------------------------------------------------------------------------------------------

/// Why a move stopped. In every case the downloads are where they were, whole.
#[derive(Debug, thiserror::Error)]
pub enum Stop {
    #[error("The move was cancelled.")]
    Cancelled,
    #[error("The drive is full.")]
    Full,
    #[error("The drive is gone: {}", .0.display())]
    Gone(PathBuf),
    #[error("{} changed while it was being copied.", .0.display())]
    Changed(PathBuf),
    #[error("The copy of {} is not the same as the file. The drive may be failing.", .0.display())]
    Differs(PathBuf),
    #[error("{} could not be read: {}", .0.display(), .1)]
    Read(PathBuf, String),
    #[error("{} could not be written: {}", .0.display(), .1)]
    Write(PathBuf, String),
    #[error("{} leads out of the folder with the models. Remove that link first.", .0.display())]
    Leads(PathBuf),
    #[error("The folder is not empty: {}", .0.display())]
    NotEmpty(PathBuf),
    #[error("An earlier move left files in {}.", .0.display())]
    Unsettled(PathBuf),
}

impl Stop {
    pub fn code(&self) -> &'static str {
        match self {
            Stop::Cancelled => "cancelled",
            Stop::Full => "full",
            Stop::Gone(_) => "gone",
            Stop::Changed(_) => "changed",
            Stop::Differs(_) => "differs",
            Stop::Read(..) => "read",
            Stop::Write(..) => "write",
            Stop::Leads(_) => "leads",
            Stop::NotEmpty(_) => "notEmpty",
            Stop::Unsettled(_) => "unsettled",
        }
    }

    pub fn file(&self) -> Option<&Path> {
        match self {
            Stop::Cancelled | Stop::Full => None,
            Stop::Gone(p)
            | Stop::Changed(p)
            | Stop::Differs(p)
            | Stop::Read(p, _)
            | Stop::Write(p, _)
            | Stop::Leads(p)
            | Stop::NotEmpty(p)
            | Stop::Unsettled(p) => Some(p),
        }
    }
}

impl From<Unlisted> for Stop {
    fn from(u: Unlisted) -> Stop {
        match u {
            Unlisted::Leads(p) => Stop::Leads(p),
            Unlisted::Read(p, e) => Stop::Read(p, e.to_string()),
        }
    }
}

/// The steps of a move, for the tests that stop it at each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step<'a> {
    /// The journal is written; no file is copied yet.
    Began,
    /// A part of this file is about to be written.
    Writing(&'a str),
    /// This file's bytes are on the disk under its temporary name.
    Written(&'a str),
    /// This file has been compared and has its name.
    Named(&'a str),
    /// Every file is there; the old folder was listed again.
    Compared,
    /// The new folder says it is whole; the note still names the old one.
    Marked,
    /// The note names the new folder.
    Switched,
}

pub type Hook<'a> = &'a (dyn Fn(Step<'_>) -> io::Result<()> + Sync);

/// One move of the downloads of `home` to `to` (`None`: the usual place).
pub struct Move<'a> {
    pub home: &'a Path,
    pub to: Option<&'a Path>,
    pub cancelled: &'a (dyn Fn() -> bool + Sync),
    /// Bytes done and in all (each file counts twice: written, and read back).
    pub said: &'a (dyn Fn(u64, u64) + Sync),
    pub hook: Option<Hook<'a>>,
}

/// A finished move.
#[derive(Debug, PartialEq, Eq)]
pub struct Moved {
    pub files: usize,
    pub bytes: u64,
    /// What stayed in the old folder because OVS did not put it there.
    pub others: Vec<PathBuf>,
}

impl Move<'_> {
    /// Does it, or stops and says why. `_alone`: nothing uses the models meanwhile.
    pub fn run(&self, _alone: &Alone) -> Result<Moved, Stop> {
        let place = folder::place(self.home);
        if !place.there() {
            return Err(Stop::Gone(
                place.folder().unwrap_or(self.home).to_path_buf(),
            ));
        }
        let was = place.folder().map(Path::to_path_buf);
        let earlier = match left(self.home) {
            Left::Nothing => None,
            Left::Copy(j) if j.to.as_deref() == self.to => Some(j),
            Left::Copy(j) => {
                return Err(Stop::Unsettled(j.to.unwrap_or_else(|| self.home.into())));
            }
            Left::Old(j) => {
                return Err(Stop::Unsettled(j.from.unwrap_or_else(|| self.home.into())));
            }
        };
        // Not another disk that has the letter now, nor somebody's folder that came there since the look.
        if let Some(f) = self.to {
            match &earlier {
                Some(e) if !e.copy_there(self.home) => return Err(Stop::Gone(f.to_path_buf())),
                None if std::fs::symlink_metadata(f.join(MARK)).is_ok() => {
                    return Err(Stop::NotEmpty(f.join(MARK)));
                }
                _ => {}
            }
        }
        let from = layout(self.home, was.as_deref());
        let to = layout(self.home, self.to);
        let found = scan(&from)?;
        let mut j = Journal {
            id: earlier
                .as_ref()
                .map_or_else(crate::jobs::random_uuid, |e| e.id.clone()),
            from: was,
            from_id: match &place {
                Place::Moved(n) => Some(n.id.clone()),
                _ => None,
            },
            to: self.to.map(Path::to_path_buf),
            files: found.files.clone(),
            links: found.links.clone(),
            flat: !found.links.is_empty() && !self.takes_links(),
            stay: Vec::new(),
            done: false,
            why: None,
            file: None,
        };
        j.stay = self.clear_way(&j, earlier.as_ref(), &to)?;
        let r = match self.begin(&j) {
            // Nothing is written: there is nothing to go on with or to delete.
            Err(stop) if earlier.is_none() => {
                if let Some(f) = self.to {
                    let _ = std::fs::remove_dir(f);
                }
                let _ = drop_journal(self.home);
                return Err(stop);
            }
            begun => begun.and_then(|()| self.go(&j, &found, &from, &to)),
        };
        match r {
            Ok(()) => {
                // Nothing was there: nothing is left to ask about.
                if j.files.is_empty() && j.links.is_empty() {
                    let _ = drop_journal(self.home);
                }
                Ok(Moved {
                    files: j.files.len(),
                    bytes: j.bytes(),
                    others: {
                        // Also what this very try put aside.
                        let aside = scan(&to).into_iter().flat_map(|f| f.files);
                        let aside = aside.map(|f| f.rel).filter(|r| r.contains(ASIDE));
                        let stay: BTreeSet<String> = j.stay.iter().cloned().chain(aside).collect();
                        let stay = stay.iter().filter_map(|r| to.of(r));
                        found.others.into_iter().chain(stay).collect()
                    },
                })
            }
            Err(stop) => {
                j.why = Some(stop.code().into());
                j.file = stop.file().map(Path::to_path_buf);
                let _ = write_journal(self.home, &j);
                Err(stop)
            }
        }
    }

    fn step(&self, s: Step<'_>) -> io::Result<()> {
        self.hook.map_or(Ok(()), |h| h(s))
    }

    /// Whether a link can be made where the files go.
    fn takes_links(&self) -> bool {
        let Some(dir) = nearest(self.to.unwrap_or(self.home)) else {
            return false;
        };
        let probe = dir.join(format!(".ovs-link-{}", &crate::jobs::random_uuid()[..8]));
        let ok = make_link(Path::new("nowhere"), &probe).is_ok();
        let _ = std::fs::remove_file(&probe);
        ok
    }

    /// The new place holds nothing but what an earlier try at this very move wrote. Half-written files go (the file
    /// itself is in the list); a copy whose file is no longer in the folder in use may be the last one, so it stays, and
    /// is answered here. Written whole it is a model or an add-on there like the others, which the person can remove.
    fn clear_way(
        &self,
        j: &Journal,
        earlier: Option<&Journal>,
        to: &Layout,
    ) -> Result<Vec<String>, Stop> {
        let there = scan(to)?;
        let wanted: HashSet<String> = j.copies().into_iter().map(|c| c.to).collect();
        let links: HashSet<&str> = if j.flat {
            HashSet::new()
        } else {
            j.links.iter().map(|l| l.rel.as_str()).collect()
        };
        let before = earlier.map_or(&[][..], |e| &e.stay);
        let mine: HashSet<String> = earlier
            .iter()
            .flat_map(|e| e.copies().into_iter().map(|c| c.to))
            .chain(before.iter().cloned())
            .collect();
        let my_links: HashSet<&str> = earlier
            .iter()
            .flat_map(|e| e.links.iter().map(|l| l.rel.as_str()))
            .chain(before.iter().map(String::as_str))
            .collect();
        let at = |rel: &str| to.of(rel).unwrap_or_default();
        let (mut go, mut stay) = (Vec::new(), Vec::new());
        for f in &there.files {
            if f.rel.contains(ASIDE) && mine.contains(unaside(&f.rel)) {
                stay.push(f.rel.clone());
                continue;
            }
            let name = f.rel.strip_suffix(PART).unwrap_or(&f.rel);
            if !mine.contains(name) {
                return Err(Stop::NotEmpty(at(&f.rel)));
            }
            if !wanted.contains(name) {
                stay.push(name.to_string());
            } else if name != f.rel {
                go.push(at(&f.rel));
            }
        }
        for l in &there.links {
            if !my_links.contains(l.rel.as_str()) {
                return Err(Stop::NotEmpty(at(&l.rel)));
            }
            if !links.contains(l.rel.as_str()) {
                stay.push(l.rel.clone());
            }
        }
        for p in go {
            std::fs::remove_file(&p).map_err(|e| Stop::Write(p, e.to_string()))?;
        }
        Ok(stay)
    }

    fn mark(&self, j: &Journal, whole: bool) -> io::Result<()> {
        let mark = Mark {
            id: j.id.clone(),
            home: self.home.to_path_buf(),
            whole,
        };
        self.to.map_or(Ok(()), |f| folder::write_mark(f, &mark))
    }

    /// What says that a move is going on: here, and in the new folder.
    fn begin(&self, j: &Journal) -> Result<(), Stop> {
        write_journal(self.home, j)
            .map_err(|e| Stop::Write(self.home.join(JOURNAL), e.to_string()))?;
        if self.to.is_none() {
            checked::comes_home(self.home, j.from_id.as_deref())
                .map_err(|e| Stop::Write(self.home.to_path_buf(), e.to_string()))?;
        }
        self.mark(j, false)
            .map_err(|e| self.write_stop(j, self.to.unwrap_or(self.home), e))
    }

    fn go(&self, j: &Journal, found: &Found, from: &Layout, to: &Layout) -> Result<(), Stop> {
        self.step(Step::Began)
            .map_err(|e| self.write_stop(j, &to.hf, e))?;
        let copies = j.copies();
        let total = copies.iter().map(|c| c.size).sum::<u64>() * 2;
        let mut done = 0;
        let mut buf = Aligned::new();
        // What each file holds, for the home's record ([`checked`]).
        let mut sums = Vec::new();
        for c in &copies {
            let sum = self.copy(j, c, from, to, &mut buf, &mut |n| {
                done += n;
                (self.said)(done, total);
            })?;
            sums.push((c.to.clone(), c.size, sum));
        }
        if !j.flat {
            let ends = Ends::of(&j.links);
            for l in &j.links {
                self.link(j, l, to)?;
                let end = ends.end(l);
                let of = sums.iter().find(|(rel, ..)| Some(rel.as_str()) == end);
                if let Some((_, size, sum)) = of.cloned() {
                    sums.push((l.rel.clone(), size, sum));
                }
            }
        }
        // What was copied is still what is there: nothing came, went or was written meanwhile.
        let again = scan(from)?;
        if again.files != found.files || again.links != found.links {
            let odd = again
                .files
                .iter()
                .find(|f| !found.files.contains(f))
                .or_else(|| found.files.iter().find(|f| !again.files.contains(f)));
            return Err(Stop::Changed(
                odd.and_then(|f| from.of(&f.rel))
                    .unwrap_or_else(|| from.hf.clone()),
            ));
        }
        if (self.cancelled)() {
            return Err(Stop::Cancelled);
        }
        self.step(Step::Compared)
            .map_err(|e| self.write_stop(j, &to.hf, e))?;
        let note = self.to.map(|f| Note {
            folder: f.to_path_buf(),
            id: j.id.clone(),
        });
        let switched = self
            .mark(j, true)
            .and_then(|()| self.step(Step::Marked))
            .map_err(|e| self.write_stop(j, self.to.unwrap_or(&to.hf), e))
            .and_then(|()| {
                let done = Journal {
                    done: true,
                    ..j.clone()
                };
                let to = self.to.map(|_| j.id.as_str());
                write_journal(self.home, &done)
                    .and_then(|()| checked::moved(self.home, j.from_id.as_deref(), to, sums))
                    .and_then(|()| folder::point(self.home, note.as_ref()))
                    .map_err(|e| Stop::Write(self.home.to_path_buf(), e.to_string()))
            });
        if let Err(stop) = switched
            && folder::place(self.home) != note.map_or(Place::Usual, Place::Moved)
        {
            // Not in use after all: a stopped copy again, to go on with.
            let _ = self.mark(j, false);
            return Err(stop);
        }
        // From here on the move is done: nothing below may say otherwise.
        let _ = self.step(Step::Switched);
        Ok(())
    }

    /// What an error while writing `path` means.
    fn write_stop(&self, j: &Journal, path: &Path, e: io::Error) -> Stop {
        if matches!(
            e.kind(),
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
        ) {
            return Stop::Full;
        }
        if let Some(f) = self.to
            && folder::mark_of(f).is_none_or(|m| m.id != j.id)
            && nearest(f).is_none_or(|n| n != f)
        {
            return Stop::Gone(f.to_path_buf());
        }
        Stop::Write(path.to_path_buf(), e.to_string())
    }

    fn read_stop(&self, j: &Journal, path: &Path, e: io::Error) -> Stop {
        match &j.from {
            Some(f) if !j.old_there(self.home) => Stop::Gone(f.clone()),
            _ => Stop::Read(path.to_path_buf(), e.to_string()),
        }
    }

    fn copy(
        &self,
        j: &Journal,
        c: &Copy,
        from: &Layout,
        to: &Layout,
        buf: &mut Aligned,
        did: &mut dyn FnMut(u64),
    ) -> Result<[u8; 32], Stop> {
        if (self.cancelled)() {
            return Err(Stop::Cancelled);
        }
        let (Some(src), Some(dst)) = (from.of(&c.from), to.of(&c.to)) else {
            return Err(Stop::Changed(PathBuf::from(&c.from)));
        };
        let read = |e| self.read_stop(j, &src, e);
        let write = |e| self.write_stop(j, &dst, e);
        let same = |m: io::Result<Metadata>| {
            m.is_ok_and(|m| m.is_file() && m.len() == c.size && written_at(&m) == c.at)
        };
        let mut f = open_source(&src).map_err(read)?;
        if !same(f.metadata()) {
            return Err(Stop::Changed(src));
        }
        // Copied by an earlier try: compared again, not copied again.
        if std::fs::symlink_metadata(&dst).is_ok_and(|m| m.is_file() && m.len() == c.size) {
            let a = self
                .hash(&mut f, c.size, buf, did)
                .map_err(|e| e.or(read))?;
            let b = self
                .read_back(&dst, c.size, buf, did)
                .map_err(|e| e.or(write))?;
            if a == b && same(f.metadata()) {
                return Ok(a);
            }
            return Err(if a == b {
                Stop::Changed(src)
            } else {
                // One of the two is not right, and nobody knows which: the next try copies it anew beside this one.
                aside(&dst).map_err(write)?;
                Stop::Differs(src)
            });
        }
        let dir = dst.parent().unwrap_or(&dst);
        std::fs::create_dir_all(dir).map_err(write)?;
        let mut name = dst.as_os_str().to_owned();
        name.push(PART);
        let part = PathBuf::from(name);
        // Flushed: below, before it is compared and gets its name.
        let mut out = File::create(&part).map_err(write)?;
        let mut hash = Sha256::new();
        let mut at = 0;
        loop {
            if (self.cancelled)() {
                return Err(Stop::Cancelled);
            }
            let b = buf.whole();
            let n = f.read(b).map_err(read)?;
            if n == 0 {
                break;
            }
            self.step(Step::Writing(&c.to)).map_err(write)?;
            hash.update(&b[..n]);
            out.write_all(&b[..n]).map_err(write)?;
            at += n as u64;
            did(n as u64);
        }
        if at != c.size || !same(f.metadata()) || !same(std::fs::symlink_metadata(&src)) {
            return Err(Stop::Changed(src));
        }
        // The file's own time, by which the two are known to be the same later ([`equal`]). A drive that keeps none
        // only makes that slower.
        let _ = out.set_modified(UNIX_EPOCH + Duration::from_nanos(c.at));
        ovs_disk::sync(&out, &part).map_err(write)?;
        drop(out);
        self.step(Step::Written(&c.to)).map_err(write)?;
        let back = self
            .read_back(&part, c.size, buf, did)
            .map_err(|e| e.or(write))?;
        if back != <[u8; 32]>::from(hash.finalize()) {
            return Err(Stop::Differs(src));
        }
        // An earlier try copied it before it was written again.
        if std::fs::symlink_metadata(&dst).is_ok_and(|m| m.is_file()) {
            aside(&dst).map_err(write)?;
        }
        publish(&part, &dst).map_err(write)?;
        self.step(Step::Named(&c.to)).map_err(write)?;
        Ok(back)
    }

    fn link(&self, j: &Journal, l: &Link, to: &Layout) -> Result<(), Stop> {
        let at = to.of(&l.rel).unwrap_or_default();
        let write = |e| self.write_stop(j, &at, e);
        let want = from_link(&l.rel, &l.to);
        if std::fs::read_link(&at).is_ok_and(|t| t == want) {
            return Ok(());
        }
        let _ = std::fs::remove_file(&at);
        if let Some(d) = at.parent() {
            std::fs::create_dir_all(d).map_err(write)?;
        }
        make_link(&want, &at).map_err(write)
    }

    /// The SHA-256 of a written file, read from the disk and not from the system's memory of what was written.
    fn read_back(
        &self,
        path: &Path,
        size: u64,
        buf: &mut Aligned,
        did: &mut dyn FnMut(u64),
    ) -> Result<[u8; 32], Halt> {
        let mut f = open_uncached(path).map_err(Halt::Error)?;
        self.hash(&mut f, size, buf, did)
    }

    fn hash(
        &self,
        f: &mut File,
        size: u64,
        buf: &mut Aligned,
        did: &mut dyn FnMut(u64),
    ) -> Result<[u8; 32], Halt> {
        let mut hash = Sha256::new();
        let mut at = 0;
        // Ends by the size: past the end an uncached file cannot be read at all.
        while at < size {
            if (self.cancelled)() {
                return Err(Halt::Cancelled);
            }
            let b = buf.whole();
            let n = f.read(b).map_err(Halt::Error)?;
            if n == 0 {
                break;
            }
            hash.update(&b[..n]);
            at += n as u64;
            did(n as u64);
        }
        Ok(hash.finalize().into())
    }
}

/// Whether [`aside`] gave this name.
pub(super) fn is_aside(name: &str) -> bool {
    name.rsplit_once(ASIDE)
        .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Gives `file` another name beside its own, one nothing has.
pub(super) fn aside(file: &Path) -> io::Result<()> {
    let mut n = 1;
    loop {
        let mut to = file.as_os_str().to_owned();
        to.push(format!("{ASIDE}{n}"));
        let to = PathBuf::from(to);
        if std::fs::symlink_metadata(&to).is_err() {
            // Not flushed: its bytes are on the disk since it was copied.
            return std::fs::rename(file, to);
        }
        n += 1;
    }
}

/// Another program (a virus scanner) may look into the new file for a moment: that does not end a move of hours.
fn publish(part: &Path, to: &Path) -> io::Result<()> {
    let mut wait = 50;
    loop {
        match ovs_disk::publish(part, to) {
            Err(e)
                if wait < 3000 && part.is_file() && e.kind() == io::ErrorKind::PermissionDenied =>
            {
                std::thread::sleep(Duration::from_millis(wait));
                wait *= 2;
            }
            r => return r,
        }
    }
}

enum Halt {
    Cancelled,
    Error(io::Error),
}

impl Halt {
    fn or(self, f: impl FnOnce(io::Error) -> Stop) -> Stop {
        match self {
            Halt::Cancelled => Stop::Cancelled,
            Halt::Error(e) => f(e),
        }
    }
}

/// `path`, or the nearest folder above it that is there.
pub fn nearest(path: &Path) -> Option<&Path> {
    path.ancestors()
        .find(|p| !p.as_os_str().is_empty() && p.exists())
}

/// A buffer an uncached read takes: it starts at a multiple of 4096, and so is its length.
struct Aligned(Vec<u8>, usize);

impl Aligned {
    fn new() -> Aligned {
        let v = vec![0u8; BUFFER + 4096];
        let at = v.as_ptr().align_offset(4096);
        Aligned(v, if at > 4096 { 0 } else { at })
    }
    fn whole(&mut self) -> &mut [u8] {
        let at = self.1;
        &mut self.0[at..at + BUFFER]
    }
}

/// Opened so that nobody writes it meanwhile, where the system can promise that.
fn open_source(path: &Path) -> io::Result<File> {
    let mut o = File::options();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(1); // FILE_SHARE_READ
    }
    o.open(path)
}

fn open_uncached(path: &Path) -> io::Result<File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
        if let Ok(f) = File::options()
            .read(true)
            .custom_flags(FILE_FLAG_NO_BUFFERING)
            .open(path)
        {
            return Ok(f);
        }
    }
    File::open(path)
}

// ---------------------------------------------------------------------------------------------------------------------
// Deleting what a move left
// ---------------------------------------------------------------------------------------------------------------------

/// What a deletion did.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Deleted {
    pub files: usize,
    pub bytes: u64,
    /// What stayed: not OVS's, changed since the move, without its copy in the new folder, or in use.
    pub kept: Vec<PathBuf>,
    /// The folder is not there (or another disk is in its place): nothing was deleted, and it stays remembered.
    pub away: bool,
}

/// Why nothing was deleted.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum NotDeleted {
    #[error("There is nothing to delete.")]
    Nothing,
    #[error("The folder with the AI models is not there now, so the old one was not touched.")]
    Away,
    #[error("The old folder and the one in use are the same folder. Nothing was deleted.")]
    Same,
}

/// Whether two times say that nothing was written since the two were compared: the very same, and known. A drive that
/// rounds them (exFAT to 10 ms, FAT to 2 s) or keeps none makes that slower, never less sure.
fn same_time(a: u64, b: u64) -> bool {
    a == b && a != 0
}

/// Whether two files hold the same bytes. A copy gets the time of its file when the two have been compared, so the same
/// size and time are enough; where the times differ (a drive that rounds them, a file written since) both are read.
fn equal(a: &Path, b: &Path) -> bool {
    let (Ok(x), Ok(y)) = (std::fs::symlink_metadata(a), std::fs::symlink_metadata(b)) else {
        return false;
    };
    x.is_file()
        && y.is_file()
        && x.len() == y.len()
        && (same_time(written_at(&x), written_at(&y)) || same_bytes(a, b).unwrap_or(false))
}

fn same_bytes(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    let mut buf = (vec![0; BUFFER], vec![0; BUFFER]);
    loop {
        let n = a.read(&mut buf.0)?;
        if n == 0 {
            return Ok(b.read(&mut buf.1)? == 0);
        }
        b.read_exact(&mut buf.1[..n])?;
        if buf.0[..n] != buf.1[..n] {
            return Ok(false);
        }
    }
}

/// Whether two places are the same files: a link made by hand from one to the other, a drive under two letters.
fn overlap(a: &Layout, b: &Layout) -> bool {
    a.parts()
        .into_iter()
        .zip(b.parts())
        .any(|((_, a), (_, b))| {
            matches!((a.canonicalize(), b.canonicalize()),
            (Ok(a), Ok(b)) if a.starts_with(&b) || b.starts_with(&a))
        })
}

/// Deletes the downloads from the folder they were moved out of. Each file only when it is still the one that was
/// copied and its copy is in the folder in use, the same.
pub fn delete_old(home: &Path, _in_use: &InUse) -> Result<Deleted, NotDeleted> {
    let l = left(home);
    let away = !l.there(home);
    let Left::Old(j) = l else {
        return Err(NotDeleted::Nothing);
    };
    if !folder::place(home).there() {
        return Err(NotDeleted::Away);
    }
    let mut d = Deleted::default();
    if away {
        d.away = true;
        return Ok(d);
    }
    let old = layout(home, j.from.as_deref());
    let new = layout(home, j.to.as_deref());
    if overlap(&old, &new) {
        return Err(NotDeleted::Same);
    }
    let mut copies: std::collections::HashMap<String, Vec<PathBuf>> = Default::default();
    for c in j.copies() {
        let to = new.of(&c.to).unwrap_or_default();
        copies.entry(c.from).or_default().push(to);
    }
    // What says that a model is installed goes first: cut off half way, none looks whole that is not.
    let mut files: Vec<&Item> = j.files.iter().collect();
    files.sort_by_key(|f| !says_installed(&f.rel));
    for f in files {
        let Some(p) = old.of(&f.rel) else { continue };
        let Ok(m) = std::fs::symlink_metadata(&p) else {
            continue; // gone already
        };
        let listed = m.is_file() && m.len() == f.size && written_at(&m) == f.at;
        let copied = || {
            let to = copies.get(&f.rel);
            to.is_some_and(|to| to.iter().all(|t| equal(&p, t)))
        };
        if listed && real_folders(&old, &p) && copied() && std::fs::remove_file(&p).is_ok() {
            d.files += 1;
            d.bytes += f.size;
        } else {
            d.kept.push(p);
        }
    }
    for l in &j.links {
        remove_link(&old, &l.rel, &new);
    }
    finish(&old, j.from.as_deref(), &[], &mut d);
    let _ = drop_journal(home);
    Ok(d)
}

/// Deletes whatever the last move left, before the downloads in use go too (the program is being removed).
pub(super) fn delete_left(home: &Path, alone: &Alone) -> Option<Deleted> {
    let held = InUse::with(alone);
    match left(home) {
        Left::Nothing => None,
        Left::Old(_) => delete_old(home, &held).ok(),
        Left::Copy(_) => delete_copy(home, &held).ok(),
    }
}

/// The add-ons of `l` that were made from the person's own files, by id with their names. One that does not say where it
/// is from counts as one: only what surely was downloaded can be downloaded again.
pub(super) fn own_addons(l: &Layout) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(&l.addons).into_iter().flatten().flatten() {
        let id = e.file_name().to_string_lossy().into_owned();
        let file = e.path().join("addon.json");
        if id.starts_with('.') || std::fs::symlink_metadata(&file).is_err() {
            continue;
        }
        let v: serde_json::Value = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if !matches!(v["source"].as_str(), Some("verified" | "huggingface")) {
            let name = v["name"].as_str().unwrap_or(&id).to_string();
            out.push((id, name));
        }
    }
    out.sort();
    out
}

/// Whether `rel` is a file of one of `own`.
pub(super) fn of_own(own: &[(String, String)], rel: &str) -> bool {
    let mut at = rel.split('/');
    at.next() == Some("addons") && at.next().is_some_and(|a| own.iter().any(|(id, _)| id == a))
}

/// Deletes the downloads in use, or (`own`) the add-ons from the person's own files among them: the person said so of
/// these. Only OVS's files, and never through a link.
pub(super) fn delete_in_use(home: &Path, own: bool, _alone: &Alone) -> Deleted {
    let place = folder::place(home);
    let l = place.layout(home);
    let mut d = Deleted::default();
    let theirs = own_addons(&l);
    let found = match scan(&l) {
        Ok(f) => f,
        Err(Unlisted::Leads(p) | Unlisted::Read(p, _)) => {
            d.kept.push(p);
            return d;
        }
    };
    for f in &found.files {
        if of_own(&theirs, &f.rel) != own {
            continue;
        }
        let Some(p) = l.of(&f.rel) else { continue };
        if real_folders(&l, &p) && std::fs::remove_file(&p).is_ok() {
            d.files += 1;
            d.bytes += f.size;
        } else {
            d.kept.push(p);
        }
    }
    for x in &found.links {
        if of_own(&theirs, &x.rel) == own
            && let Some(p) = l.of(&x.rel)
            && real_folders(&l, &p)
        {
            let _ = std::fs::remove_file(&p);
        }
    }
    finish(
        &l,
        place.folder(),
        if own { &[][..] } else { &theirs },
        &mut d,
    );
    let _ = drop_journal(home);
    if place.folder().is_some_and(|f| folder::mark_of(f).is_none()) {
        let _ = folder::point(home, None);
    }
    d
}

/// Deletes what a stopped move had copied. Each file only while the one it was made from is in the folder in use, the
/// same.
pub fn delete_copy(home: &Path, _in_use: &InUse) -> Result<Deleted, NotDeleted> {
    let l = left(home);
    let away = !l.there(home);
    let Left::Copy(j) = l else {
        return Err(NotDeleted::Nothing);
    };
    if !folder::place(home).there() {
        return Err(NotDeleted::Away);
    }
    let mut d = Deleted::default();
    if away {
        d.away = true;
        return Ok(d);
    }
    let from = layout(home, j.from.as_deref());
    let to = layout(home, j.to.as_deref());
    if overlap(&from, &to) {
        return Err(NotDeleted::Same);
    }
    let mut copies = j.copies();
    copies.reverse(); // what says that a model is installed first
    for c in copies {
        let (Some(src), Some(p)) = (from.of(&c.from), to.of(&c.to)) else {
            continue;
        };
        let mut part = p.as_os_str().to_owned();
        part.push(PART);
        for (p, whole) in [(PathBuf::from(part), false), (p, true)] {
            let Ok(m) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            // Half a file is the beginning of one that is there.
            let there = if whole {
                equal(&src, &p)
            } else {
                m.is_file()
                    && std::fs::symlink_metadata(&src)
                        .is_ok_and(|s| s.is_file() && s.len() == c.size && written_at(&s) == c.at)
            };
            if there && real_folders(&to, &p) && std::fs::remove_file(&p).is_ok() {
                d.files += 1;
                d.bytes += m.len();
            } else {
                d.kept.push(p);
            }
        }
    }
    if !j.flat {
        for l in &j.links {
            remove_link(&to, &l.rel, &from);
        }
    }
    // What stayed may be the last there is of it: the move can still go on from there.
    if !finish(&to, j.to.as_deref(), &[], &mut d) {
        let _ = drop_journal(home);
    }
    Ok(d)
}

/// Whether every folder between the place `l` and `file` is a folder and no link, so that nothing is deleted through one
/// put there since. Asked anew for each file.
fn real_folders(l: &Layout, file: &Path) -> bool {
    let Some((name, root)) = l.parts().into_iter().find(|(_, r)| file.starts_with(r)) else {
        return false;
    };
    let above = above(name, root);
    file.ancestors()
        .skip(1)
        .take_while(|d| d.starts_with(above))
        .all(|d| std::fs::symlink_metadata(d).is_ok_and(|m| m.is_dir()))
}

/// Removes the link `rel` of `l` when the folder in use has it too (as a link, or the file it led to), or when it leads
/// nowhere any more: its file was deleted from `l` a moment ago, and the folder in use has that under another name.
fn remove_link(l: &Layout, rel: &str, in_use: &Layout) {
    let has = |p: PathBuf| std::fs::metadata(p).is_ok_and(|m| m.is_file());
    if let Some(p) = l.of(rel)
        && std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_symlink())
        && real_folders(l, &p)
        && (in_use.of(rel).is_some_and(has)
            || std::fs::metadata(&p).is_err_and(|e| e.kind() == io::ErrorKind::NotFound))
    {
        let _ = std::fs::remove_file(&p);
    }
}

/// The empty folders go, and the mark once none of OVS's files is there: a folder with one stays a folder OVS can use.
/// What is still there is named, but for the add-ons `own`. → whether OVS's files are still there.
fn finish(l: &Layout, folder: Option<&Path>, own: &[(String, String)], d: &mut Deleted) -> bool {
    for (_, root) in l.parts() {
        if std::fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
            prune(root);
        }
    }
    let mut kept: BTreeSet<PathBuf> = d.kept.drain(..).collect();
    // Not readable: there may be some.
    let mut some = true;
    if let Ok(f) = scan(l) {
        some = !f.files.is_empty();
        let named = f.files.iter().filter(|f| !of_own(own, &f.rel));
        kept.extend(named.filter_map(|f| l.of(&f.rel)));
        // Not a folder whose files are named already (an add-on of which only a file could not go).
        let of_kept = |o: &PathBuf| kept.iter().any(|k| k.starts_with(o));
        let others: Vec<PathBuf> = f.others.into_iter().filter(|o| !of_kept(o)).collect();
        kept.extend(others);
    }
    if let Some(f) = folder {
        let mark = f.join(MARK);
        if !some {
            let _ = std::fs::remove_file(&mark);
        }
        // Only when nothing else is in it.
        if std::fs::remove_dir(f).is_err()
            && let Ok(rd) = std::fs::read_dir(f)
        {
            let parts = l.parts().map(|(_, p)| p.to_path_buf());
            kept.extend(
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| !parts.contains(p) && *p != mark),
            );
        }
    }
    d.kept = kept.into_iter().collect();
    some
}

/// Removes the folders below `dir` that hold nothing, and `dir`. The system refuses to remove one that holds a file.
fn prune(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            prune(&e.path());
        }
    }
    let _ = std::fs::remove_dir(dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where no links can be made, each file is written once, under the name it is loaded by.
    #[test]
    fn a_place_without_links_gets_a_file_only_where_the_last_link_to_it_is() {
        let link = |rel: &str, to: &str| Link {
            rel: rel.into(),
            to: to.into(),
        };
        let item = |rel: &str| Item {
            rel: rel.into(),
            size: 1,
            at: 1,
        };
        let j = Journal {
            id: "x".into(),
            from: None,
            from_id: None,
            to: None,
            files: vec![item("hub/blobs/ab/abc"), item("hub/r/refs/main")],
            links: vec![
                link("hub/r/blobs/e", "hub/blobs/ab/abc"),
                link("hub/r/snapshots/c/w", "hub/r/blobs/e"),
            ],
            flat: true,
            stay: Vec::new(),
            done: false,
            why: None,
            file: None,
        };
        let to: Vec<(String, String)> = j.copies().into_iter().map(|c| (c.from, c.to)).collect();
        let same = |from: &str, to: &str| (from.to_string(), to.to_string());
        assert_eq!(
            to,
            [
                same("hub/r/refs/main", "hub/r/refs/main"),
                same("hub/blobs/ab/abc", "hub/r/snapshots/c/w"),
            ]
        );
        let round = [link("a", "b"), link("b", "a")];
        assert_eq!(Ends::of(&round).end(&round[0]), None);
    }

    #[test]
    fn only_the_very_same_known_time_stands_for_the_same_bytes() {
        let at = 1_797_970_871_864_757_200;
        assert!(same_time(at, at));
        assert!(!same_time(at, at / 10_000_000 * 10_000_000), "exFAT");
        assert!(!same_time(at, at + 100), "written again at once");
        assert!(!same_time(0, 0), "a drive that keeps none");
    }
}
