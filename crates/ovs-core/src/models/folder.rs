//! Where the downloads are: the weights (`hf`, and `files` from GitHub releases), which models are installed (`installed`) and the add-ons (`addons`).
//! In the OVS home, or in a folder the person moved them to ([`super::folder_move`]). Everything that builds a path to
//! one of them asks [`super::Paths`], which asks here; nothing else knows the place.
//!
//! - `<home>/models-folder.json` ([`Note`]) names the folder; without it they are in the usual place. It is read each time,
//!   so every OVS on this home sees a move at once.
//! - `<folder>/ovs-models.json` ([`Mark`]) carries the same id: another disk under the same letter is not the folder.
//! - `<home>/models.lock` is held by who uses the models (shared, any number: each engine process, each request that
//!   starts or changes a model) and by who moves them (alone). An OS lock: it works between two OVS, and ends with its
//!   process however that ends.
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::errors::ApiError;

const NOTE: &str = "models-folder.json";
pub(super) const MARK: &str = "ovs-models.json";
const LOCK: &str = "models.lock";

/// `<home>/models-folder.json`: the folder the downloads were moved to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub folder: PathBuf,
    pub id: String,
}

/// `<folder>/ovs-models.json`: this folder holds the downloads of the OVS at `home`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub id: String,
    pub home: PathBuf,
    /// Everything is there. `false` while a move writes into it, and after one that stopped.
    #[serde(default = "yes")]
    pub whole: bool,
}

fn yes() -> bool {
    true
}

/// The four folders, wherever they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    /// `HF_HOME`: the Hugging Face cache, `hub/models--org--name/…`.
    pub hf: PathBuf,
    /// `<sha256>/<name>` for each file from a GitHub release ([`super::release`]). Beside `hf`: the engine looks there.
    pub files: PathBuf,
    /// `<id>.json` for each installed model.
    pub installed: PathBuf,
    /// `<id>/` for each add-on.
    pub addons: PathBuf,
}

impl Layout {
    /// The usual place.
    pub fn usual(home: &Path) -> Layout {
        Layout {
            hf: home.join("models").join("hf"),
            files: home.join("models").join("files"),
            installed: home.join("models").join("installed"),
            addons: home.join("addons"),
        }
    }

    /// In a folder of their own.
    pub fn at(folder: &Path) -> Layout {
        Layout {
            hf: folder.join("hf"),
            files: folder.join("files"),
            installed: folder.join("installed"),
            addons: folder.join("addons"),
        }
    }

    /// The four with the name each has in a folder of their own.
    pub fn parts(&self) -> [(&'static str, &Path); 4] {
        [
            ("hf", &self.hf),
            ("files", &self.files),
            ("installed", &self.installed),
            ("addons", &self.addons),
        ]
    }

    /// `rel` (`hf/hub/…`, as listed from any place) here.
    pub fn of(&self, rel: &str) -> Option<PathBuf> {
        let (part, rest) = rel.split_once('/')?;
        let (_, at) = self.parts().into_iter().find(|(n, _)| *n == part)?;
        Some(rest.split('/').fold(at.to_path_buf(), |p, s| p.join(s)))
    }
}

/// Where the downloads are, as the home says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// In the OVS home.
    Usual,
    Moved(Note),
    /// The note is there and does not read. Not "the usual place": OVS would find nothing there and offer to download
    /// everything again.
    Lost,
}

pub fn place(home: &Path) -> Place {
    let file = home.join(NOTE);
    // Another OVS may be putting a new note in its place this moment.
    for wait in [5, 20, 60] {
        match std::fs::read(&file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Place::Usual,
            Err(_) => std::thread::sleep(Duration::from_millis(wait)),
            Ok(b) => return serde_json::from_slice(&b).map_or(Place::Lost, Place::Moved),
        }
    }
    Place::Lost
}

impl Place {
    pub fn layout(&self, home: &Path) -> Layout {
        match self {
            Place::Usual => Layout::usual(home),
            Place::Moved(n) => Layout::at(&n.folder),
            // Never made: whatever would write asks [`use_in`] first.
            Place::Lost => Layout::at(&home.join("models-folder-lost")),
        }
    }

    pub fn folder(&self) -> Option<&Path> {
        match self {
            Place::Moved(n) => Some(&n.folder),
            _ => None,
        }
    }

    /// The downloads can be read there now.
    pub fn there(&self) -> bool {
        match self {
            Place::Usual => true,
            Place::Moved(n) => mark_of(&n.folder).is_some_and(|m| m.whole && m.id == n.id),
            Place::Lost => false,
        }
    }
}

/// The mark of a folder that holds OVS's downloads.
pub fn mark_of(folder: &Path) -> Option<Mark> {
    serde_json::from_slice(&std::fs::read(folder.join(MARK)).ok()?).ok()
}

pub(super) fn write_mark(folder: &Path, mark: &Mark) -> io::Result<()> {
    ovs_disk::write_whole(&folder.join(MARK), serde_json::to_vec_pretty(mark)?)
}

/// From now on every OVS on this home finds the downloads in `to` (`None`: the usual place). One rename.
pub(super) fn point(home: &Path, to: Option<&Note>) -> io::Result<()> {
    let file = home.join(NOTE);
    match to {
        Some(n) => ovs_disk::write_whole(&file, serde_json::to_vec_pretty(n)?),
        None => match std::fs::remove_file(&file) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

/// Why the models cannot be used or changed now.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Closed {
    #[error(
        "The folder with the AI models is not there{}. Connect its drive, or choose the folder in Settings › Models. Nothing was downloaded again.",
        .0.as_ref().map(|f| format!(": {}", f.display())).unwrap_or_default()
    )]
    Away(Option<PathBuf>),
    #[error("The AI models are being moved to another folder. Try again when that is done.")]
    Moving,
}

impl Closed {
    pub fn code(&self) -> &'static str {
        match self {
            Closed::Away(_) => "ModelsAway",
            Closed::Moving => "ModelsMoving",
        }
    }
}

impl From<Closed> for ApiError {
    fn from(c: Closed) -> ApiError {
        let e = ApiError::new(StatusCode::CONFLICT, c.code(), c.to_string())
            .with_link(None, Some("models"));
        match c {
            Closed::Away(Some(f)) => e.with_fields(json!({ "folder": f.to_string_lossy() })),
            _ => e,
        }
    }
}

/// The lock file, locked. Let go of by name, not by closing it: on macOS and Linux a program that is being started has the file
/// open too for a moment, and the lock would stay as long.
#[derive(Debug)]
struct Locked(File);

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// The models are in use while this lives: nobody moves them.
#[derive(Debug)]
pub struct InUse(#[allow(dead_code)] Option<Locked>);

impl InUse {
    /// Who has the models alone may also use them.
    pub(super) fn with(_: &Alone) -> InUse {
        InUse(None)
    }
}

/// Nobody uses the models, in any OVS on this home, while this lives.
#[derive(Debug)]
pub struct Alone(#[allow(dead_code)] Locked);

fn lock_file(home: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.join(LOCK))
}

/// Says that the models are being used, and where they are. Blocking (small reads).
pub fn use_in(home: &Path) -> Result<(InUse, Layout), Closed> {
    // A home that takes no lock file cannot have its models moved either.
    let lock = match lock_file(home) {
        Ok(f) => match f.try_lock_shared() {
            Ok(()) => Some(Locked(f)),
            Err(TryLockError::WouldBlock) => return Err(Closed::Moving),
            Err(TryLockError::Error(_)) => None,
        },
        Err(_) => None,
    };
    let place = place(home);
    if !place.there() {
        return Err(Closed::Away(place.folder().map(Path::to_path_buf)));
    }
    Ok((InUse(lock), place.layout(home)))
}

/// Takes the models for a move. `Ok(None)`: something uses them.
pub fn alone(home: &Path) -> io::Result<Option<Alone>> {
    let f = lock_file(home)?;
    match f.try_lock() {
        Ok(()) => Ok(Some(Alone(Locked(f)))),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// Whether a move holds the models now.
pub fn moving(home: &Path) -> bool {
    lock_file(home).is_ok_and(|f| match f.try_lock_shared() {
        Ok(()) => {
            drop(Locked(f));
            false
        }
        Err(e) => matches!(e, TryLockError::WouldBlock),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Home(PathBuf);
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn home() -> Home {
        let d = std::env::temp_dir().join(format!(
            "ovs-folder-{}-{:08x}",
            std::process::id(),
            fastrand::u32(..)
        ));
        std::fs::create_dir_all(&d).unwrap();
        Home(d)
    }

    #[test]
    fn the_downloads_are_in_the_home_until_a_note_says_otherwise() {
        let h = home();
        assert_eq!(place(&h.0), Place::Usual);
        assert_eq!(place(&h.0).layout(&h.0), Layout::usual(&h.0));
        let to = h.0.join("다른 곳");
        let note = Note {
            folder: to.clone(),
            id: "a1".into(),
        };
        point(&h.0, Some(&note)).unwrap();
        let p = place(&h.0);
        assert_eq!(p, Place::Moved(note));
        assert_eq!(p.layout(&h.0).hf, to.join("hf"));
        point(&h.0, None).unwrap();
        assert_eq!(place(&h.0), Place::Usual);
        point(&h.0, None).unwrap();
    }

    /// A program started at that moment has the lock's file open too, until it runs (not on Windows): what was let go of
    /// is free all the same.
    #[test]
    fn a_lock_let_go_of_is_free_whoever_still_has_its_file_open() {
        let h = home();
        let alone_now = alone(&h.0).unwrap().unwrap();
        let of_a_child = alone_now.0.0.try_clone().unwrap();
        drop(alone_now);
        let (used, _) = use_in(&h.0).expect("no move holds the models any more");
        drop(of_a_child);

        let of_a_child = used.0.as_ref().unwrap().0.try_clone().unwrap();
        drop(used);
        assert!(alone(&h.0).unwrap().is_some(), "nobody uses them any more");
        drop(of_a_child);
    }

    #[test]
    fn a_folder_without_its_mark_is_not_there_and_nothing_is_used() {
        let h = home();
        let to = h.0.join("x");
        std::fs::create_dir_all(&to).unwrap();
        let note = Note {
            folder: to.clone(),
            id: "a1".into(),
        };
        point(&h.0, Some(&note)).unwrap();
        let away = Closed::Away(Some(to.clone()));
        assert_eq!(use_in(&h.0).unwrap_err(), away);
        // Another disk under the same letter, with another OVS's models.
        let other = Mark {
            id: "b2".into(),
            home: h.0.clone(),
            whole: true,
        };
        write_mark(&to, &other).unwrap();
        assert_eq!(use_in(&h.0).unwrap_err(), away);
        write_mark(
            &to,
            &Mark {
                id: "a1".into(),
                ..other
            },
        )
        .unwrap();
        assert_eq!(use_in(&h.0).unwrap().1, Layout::at(&to));
    }

    #[test]
    fn a_note_that_does_not_read_is_not_the_usual_place() {
        let h = home();
        std::fs::write(h.0.join(NOTE), [0u8; 40]).unwrap();
        assert_eq!(place(&h.0), Place::Lost);
        assert_eq!(use_in(&h.0).unwrap_err(), Closed::Away(None));
    }

    #[test]
    fn who_moves_waits_for_nobody_and_nobody_uses_what_is_moved() {
        let h = home();
        let (one, _) = use_in(&h.0).unwrap();
        let (two, _) = use_in(&h.0).unwrap();
        assert!(alone(&h.0).unwrap().is_none());
        drop(one);
        assert!(alone(&h.0).unwrap().is_none());
        drop(two);
        let a = alone(&h.0).unwrap().unwrap();
        assert!(moving(&h.0));
        assert_eq!(use_in(&h.0).unwrap_err(), Closed::Moving);
        drop(a);
        assert!(!moving(&h.0));
        assert!(use_in(&h.0).is_ok());
    }

    #[test]
    fn a_listed_file_is_found_in_either_place() {
        let l = Layout::usual(Path::new("h"));
        assert_eq!(
            l.of("hf/hub/a/b.bin"),
            Some(
                Path::new("h")
                    .join("models")
                    .join("hf")
                    .join("hub")
                    .join("a")
                    .join("b.bin")
            )
        );
        assert_eq!(
            Layout::at(Path::new("t")).of("addons/x/addon.json"),
            Some(Path::new("t").join("addons").join("x").join("addon.json"))
        );
        assert_eq!(l.of("other/x"), None);
    }
}
