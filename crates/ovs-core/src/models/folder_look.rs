//! Looking at a folder before the downloads move there: whether it can be, what is needed and free, and what kind of
//! drive it is. Writes nothing but one small file that it removes again.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;

use super::folder::{self, Layout, Place};
use super::folder_move::{self, Left, Unlisted, nearest};
use super::sysinfo::free_space_of;
use crate::process::{SpawnSpec, Spawner, spawn_with};

/// The folder made in the one the person picks. Short and without a space: paths in the Hugging Face cache are long.
pub const NAME: &str = "ovs-models";
/// What stays free after a move.
const SPARE: u64 = 1 << 30;
/// The longest path Windows gives every program.
const LONGEST: usize = 259;
const FAT32_FILE: u64 = (4 << 30) - 1;

/// A drive, as the system says.
#[derive(Debug, Clone, PartialEq)]
pub struct Drive {
    pub mount: PathBuf,
    pub free: u64,
    pub name: String,
    pub format: String,
    pub spinning: bool,
    pub removable: bool,
}

pub fn drives() -> Vec<Drive> {
    let list = sysinfo::Disks::new_with_refreshed_list();
    list.map(|disks| {
        disks
            .iter()
            .map(|d| Drive {
                mount: d.mount_point().to_path_buf(),
                free: d.available_space(),
                name: d.name().to_string_lossy().into_owned(),
                format: d.file_system().to_string_lossy().into_owned(),
                spinning: d.kind() == sysinfo::DiskKind::HDD,
                removable: d.is_removable(),
            })
            .collect()
    })
    .unwrap_or_default()
}

pub fn free_at(path: &Path, drives: &[Drive]) -> u64 {
    let list: Vec<(PathBuf, u64)> = drives.iter().map(|d| (d.mount.clone(), d.free)).collect();
    free_space_of(nearest(path).unwrap_or(path), &list)
}

fn drive_of<'a>(path: &Path, drives: &'a [Drive]) -> Option<&'a Drive> {
    let ones: Vec<(PathBuf, u64)> = drives
        .iter()
        .enumerate()
        .map(|(i, d)| (d.mount.clone(), i as u64 + 1))
        .collect();
    drives.get((free_space_of(path, &ones) as usize).checked_sub(1)?)
}

/// What makes a drive slow for models.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Slow {
    /// A spinning disk.
    Disk,
    Usb,
}

/// What the person is asked to agree to.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Look {
    /// The folder the models will be in; the home's own when `usual`.
    pub folder: PathBuf,
    pub usual: bool,
    /// What moves, in bytes.
    pub bytes: u64,
    pub free: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slow: Option<Slow>,
    /// The drive can be pulled out.
    pub detachable: bool,
    /// Files in the folder used now that OVS did not put there: they stay.
    pub others: Vec<PathBuf>,
    /// It already holds OVS's models, this many bytes of them: it is used as it is, nothing is copied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holds: Option<u64>,
    /// An earlier, stopped move to it goes on.
    pub resumes: bool,
}

/// Why the models cannot go there.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Refusal {
    #[error("Choose a folder on this PC.")]
    NotAFolder,
    #[error("The models are there already.")]
    Same,
    #[error("Models cannot be kept on a network drive. Choose a drive of this PC.")]
    Network,
    #[error("That folder is inside OVS's own folder. Choose one outside it.")]
    InsideHome,
    #[error("That folder is inside a project. Choose one outside it.")]
    InsideProject,
    #[error(
        "That folder is inside the program's folder, which updates replace. Choose another one."
    )]
    InsideApp,
    #[error("That folder is synced to the cloud ({0}). Choose one that is not.")]
    Cloud(String),
    #[error("The folder is not empty: {}", .0.display())]
    NotEmpty(PathBuf),
    #[error("Another OVS uses that folder: {}", .0.display())]
    Taken(PathBuf),
    #[error("OVS cannot write there.")]
    CannotWrite,
    #[error("Not enough space: {} are needed, {} are free.", gb(*.need), gb(*.free))]
    NoRoom { need: u64, free: u64 },
    #[error("That drive (FAT32) takes no file over 4 GB, and some models are larger.")]
    Fat32,
    #[error("The path is too long for some files. Choose a folder nearer to the drive.")]
    TooLong,
    #[error("{} leads out of the folder with the models. Remove that link first.", .0.display())]
    Leads(PathBuf),
    #[error("{0} could not be read.")]
    Unread(String),
    #[error("An earlier move left files in {}. Settle that first.", .0.display())]
    Unsettled(PathBuf),
}

impl Refusal {
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::NotAFolder => "NotAFolder",
            Refusal::Same => "SameFolder",
            Refusal::Network => "NetworkFolder",
            Refusal::InsideHome => "InsideHome",
            Refusal::InsideProject => "InsideProject",
            Refusal::InsideApp => "InsideApp",
            Refusal::Cloud(_) => "CloudFolder",
            Refusal::NotEmpty(_) => "FolderNotEmpty",
            Refusal::Taken(_) => "FolderTaken",
            Refusal::CannotWrite => "CannotWrite",
            Refusal::NoRoom { .. } => "NoRoom",
            Refusal::Fat32 => "Fat32",
            Refusal::TooLong => "PathTooLong",
            Refusal::Leads(_) => "LinkOut",
            Refusal::Unread(_) => "Unreadable",
            Refusal::Unsettled(_) => "MoveUnsettled",
        }
    }

    /// The path or name its sentence speaks of.
    pub fn about(&self) -> Option<String> {
        match self {
            Refusal::Cloud(n) | Refusal::Unread(n) => Some(n.clone()),
            Refusal::NotEmpty(p)
            | Refusal::Taken(p)
            | Refusal::Leads(p)
            | Refusal::Unsettled(p) => Some(p.display().to_string()),
            _ => None,
        }
    }
}

fn gb(b: u64) -> String {
    format!("{:.1} GB", b as f64 / 1_073_741_824.0)
}

/// The real path of `p`, which may not be there yet, without Windows' `\\?\`. `None`: a network place.
fn real(p: &Path) -> Result<PathBuf, Refusal> {
    let there = nearest(p).ok_or(Refusal::NotAFolder)?;
    let rest = p.strip_prefix(there).map_err(|_| Refusal::NotAFolder)?;
    let whole = there.canonicalize().map_err(|_| Refusal::NotAFolder)?;
    let text = whole.to_string_lossy();
    if text.starts_with(r"\\?\UNC\") || (text.starts_with(r"\\") && !text.starts_with(r"\\?\")) {
        return Err(Refusal::Network);
    }
    let at = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text));
    Ok(if rest.as_os_str().is_empty() {
        at
    } else {
        at.join(rest)
    })
}

fn within(p: &Path, dir: &Path) -> bool {
    let norm = |p: &Path| {
        let t = p.to_string_lossy().replace('\\', "/");
        let t = t.trim_end_matches('/').to_string();
        if cfg!(windows) { t.to_lowercase() } else { t }
    };
    let (p, dir) = (norm(p), norm(dir));
    p == dir || p.starts_with(&format!("{dir}/"))
}

/// The name of the sync program whose folder `p` is in.
fn cloud(p: &Path, env: impl Fn(&str) -> Option<PathBuf>, drive: Option<&Drive>) -> Option<String> {
    for k in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if env(k).is_some_and(|d| !d.as_os_str().is_empty() && within(p, &d)) {
            return Some("OneDrive".into());
        }
    }
    if let Some(d) = drive
        && d.name.contains("Google Drive")
    {
        return Some("Google Drive".into());
    }
    for c in p.components() {
        let c = c.as_os_str().to_string_lossy().to_lowercase();
        for (starts, name) in [
            ("onedrive", "OneDrive"),
            ("dropbox", "Dropbox"),
            ("google drive", "Google Drive"),
            ("googledrive", "Google Drive"),
            ("icloud", "iCloud"),
            ("nextcloud", "Nextcloud"),
            ("naver mybox", "Naver MYBOX"),
        ] {
            // "OneDrive", "OneDrive - Company", "Dropbox (Personal)", "iCloudDrive": not "Dropboxes".
            if c.strip_prefix(starts)
                .is_some_and(|r| r.is_empty() || r.starts_with([' ', '-', '(']) || r == "drive")
            {
                return Some(name.into());
            }
        }
    }
    None
}

/// What the look needs to know of this PC.
pub struct Pc<'a> {
    pub drives: &'a [Drive],
    /// The program's own folder.
    pub app: Option<PathBuf>,
    pub env: &'a dyn Fn(&str) -> Option<PathBuf>,
}

/// Looks at `picked` (`None`: the usual place) for the downloads of `home`. Blocking.
pub fn look(home: &Path, picked: Option<&Path>, pc: &Pc<'_>) -> Result<Look, Refusal> {
    let place = folder::place(home);
    let from = place.layout(home);
    let home_at = real(home).unwrap_or_else(|_| home.to_path_buf());
    let to = match picked {
        None => None,
        Some(p) => {
            if !p.is_absolute() {
                return Err(Refusal::NotAFolder);
            }
            let text = p.to_string_lossy();
            if text.starts_with(r"\\") && !text.starts_with(r"\\?\") {
                return Err(Refusal::Network);
            }
            let p = real(p)?;
            // The folder itself when it is one of ours, else one of our own in it.
            let ours = folder::mark_of(&p).is_some()
                || p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(NAME));
            Some(if ours { p } else { p.join(NAME) })
        }
    };
    if place.folder().map(|f| real(f).unwrap_or_else(|_| f.into())) == to {
        return Err(Refusal::Same);
    }
    let left = folder_move::left(home);
    let resumes = left.there(home) && matches!(&left, Left::Copy(j) if j.to == to);
    match &left {
        Left::Copy(j) if !resumes => {
            return Err(Refusal::Unsettled(j.to.clone().unwrap_or(home_at)));
        }
        Left::Old(j) => {
            return Err(Refusal::Unsettled(j.from.clone().unwrap_or(home_at)));
        }
        _ => {}
    }
    let at = to.clone().unwrap_or_else(|| home_at.clone());
    let drive = drive_of(nearest(&at).unwrap_or(&at), pc.drives);
    let mut out = Look {
        folder: to.clone().unwrap_or_else(|| home_at.join("models")),
        usual: to.is_none(),
        bytes: 0,
        free: free_at(&at, pc.drives),
        slow: drive.and_then(|d| match (d.spinning, d.removable) {
            (true, _) => Some(Slow::Disk),
            (_, true) => Some(Slow::Usb),
            _ => None,
        }),
        detachable: drive.is_some_and(|d| d.removable),
        others: Vec::new(),
        holds: None,
        resumes,
    };
    if let Some(to) = &to {
        if within(to, &home_at) {
            return Err(Refusal::InsideHome);
        }
        if to.ancestors().any(|a| a.join("project.json").is_file()) {
            return Err(Refusal::InsideProject);
        }
        if pc.app.as_ref().is_some_and(|a| within(to, a)) {
            return Err(Refusal::InsideApp);
        }
        if let Some(name) = cloud(to, pc.env, drive) {
            return Err(Refusal::Cloud(name));
        }
        if let Some(mark) = folder::mark_of(to)
            && mark.whole
            && !resumes
        {
            // Another OVS home that still uses it keeps its own lock: the two would not see each other. It may know it
            // by another letter; and one that cannot be asked (another account's) counts as using it.
            let used = || match folder::place(&mark.home) {
                Place::Moved(n) => n.id == mark.id,
                Place::Lost => true,
                Place::Usual => false,
            };
            if mark.home != home && used() {
                return Err(Refusal::Taken(mark.home));
            }
            out.holds = Some(listed(&Layout::at(to))?.bytes());
            return Ok(out);
        }
        // Of a stopped move, only its own files may be there; the move itself checks them one by one.
        if !resumes && let Some(e) = first_in(to) {
            return Err(Refusal::NotEmpty(e));
        }
    } else if !resumes {
        let there = listed(&Layout::usual(home))?;
        if let Some(f) = there.files.first() {
            let p = Layout::usual(home).of(&f.rel);
            return Err(Refusal::NotEmpty(p.unwrap_or_else(|| home.into())));
        }
    }
    let found = listed(&from)?;
    out.bytes = found.bytes();
    out.others = found.others.clone();
    if !writable(&at) {
        return Err(Refusal::CannotWrite);
    }
    if drive.is_some_and(|d| d.format.eq_ignore_ascii_case("FAT32"))
        && found.files.iter().any(|f| f.size > FAT32_FILE)
    {
        return Err(Refusal::Fat32);
    }
    let long = |l: &Layout| {
        let longest = found.files.iter().filter_map(|f| l.of(&f.rel));
        longest
            .map(|p| p.as_os_str().to_string_lossy().encode_utf16().count())
            .max()
            .unwrap_or(0)
    };
    let target = to
        .as_ref()
        .map_or_else(|| Layout::usual(home), |t| Layout::at(t));
    // `.ovs-part` is on the name while it is copied, which only OVS itself has to open.
    if cfg!(windows) && long(&target) > LONGEST && long(&target) > long(&from) {
        return Err(Refusal::TooLong);
    }
    // What an earlier try has copied is there already.
    let have = if resumes {
        listed(&target).map_or(0, |f| f.bytes())
    } else {
        0
    };
    let need = found.bytes().saturating_sub(have) + SPARE;
    if out.free < need {
        return Err(Refusal::NoRoom {
            need,
            free: out.free,
        });
    }
    Ok(out)
}

fn listed(l: &Layout) -> Result<folder_move::Found, Refusal> {
    folder_move::scan(l).map_err(|e| match e {
        Unlisted::Leads(p) => Refusal::Leads(p),
        Unlisted::Read(p, _) => Refusal::Unread(p.display().to_string()),
    })
}

fn first_in(dir: &Path) -> Option<PathBuf> {
    match std::fs::read_dir(dir) {
        Ok(mut rd) => rd.next().and_then(Result::ok).map(|e| e.path()),
        // A file by that name.
        Err(_) if dir.exists() => Some(dir.to_path_buf()),
        Err(_) => None,
    }
}

fn writable(to: &Path) -> bool {
    let Some(dir) = nearest(to) else {
        return false;
    };
    let probe = dir.join(format!(".ovs-{}", &crate::jobs::random_uuid()[..8]));
    // Not flushed: it only tells whether OVS may write here, and is removed at once.
    let ok = std::fs::write(&probe, b"ovs").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// How the drive of `at` is connected (Windows says USB only when asked in this way): `true` for USB and card readers.
pub async fn on_usb(spawner: Arc<dyn Spawner>, at: &Path) -> bool {
    let letter = at.to_string_lossy().chars().next();
    let Some(letter) = letter.filter(|c| cfg!(windows) && c.is_ascii_alphabetic()) else {
        return false;
    };
    let ask = format!("(Get-Partition -DriveLetter {letter} | Get-Disk).BusType");
    let spec =
        SpawnSpec::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &ask]);
    let said = async {
        let mut sp = spawn_with(spawner, spec).await.ok()?;
        let mut text = String::new();
        if let Some(mut out) = sp.stdout.take() {
            use tokio::io::AsyncReadExt;
            let mut b = Vec::new();
            out.read_to_end(&mut b).await.ok()?;
            text = String::from_utf8_lossy(&b).trim().to_lowercase();
        }
        let _ = sp.child.wait().await;
        Some(matches!(text.as_str(), "usb" | "sd" | "mmc" | "1394"))
    };
    tokio::time::timeout(Duration::from_secs(8), said)
        .await
        .ok()
        .flatten()
        .unwrap_or(false)
}

/// The moved folder under another drive letter: a USB drive gets the next free one.
pub fn elsewhere(home: &Path, drives: &[Drive]) -> Option<PathBuf> {
    let Place::Moved(n) = folder::place(home) else {
        return None;
    };
    let mut parts = n.folder.components();
    let first = parts.next()?;
    if !matches!(first, std::path::Component::Prefix(_)) {
        return None;
    }
    let rest: PathBuf = parts
        .filter(|c| !matches!(c, std::path::Component::RootDir))
        .collect();
    drives
        .iter()
        .map(|d| d.mount.join(&rest))
        .find(|p| folder::mark_of(p).is_some_and(|m| m.whole && m.id == n.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_folders_are_known_by_what_windows_says_and_by_name() {
        let none = |_: &str| None;
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(
            cloud(&p("C:/Users/me/OneDrive - Firma/x"), none, None),
            Some("OneDrive".into())
        );
        assert_eq!(
            cloud(&p("C:/Users/me/Dropbox (Personal)/x"), none, None),
            Some("Dropbox".into())
        );
        assert_eq!(
            cloud(&p("C:/Users/me/iCloudDrive/x"), none, None),
            Some("iCloud".into())
        );
        assert_eq!(cloud(&p("E:/dropboxes/x"), none, None), None);
        assert_eq!(cloud(&p("E:/AI/x"), none, None), None);
        let renamed = |k: &str| (k == "OneDrive").then(|| PathBuf::from("C:/Wolke"));
        assert_eq!(
            cloud(&p("C:/wolke/x"), renamed, None).is_some(),
            cfg!(windows)
        );
        assert_eq!(
            cloud(&p("C:/Wolke/x"), renamed, None),
            Some("OneDrive".into())
        );
        let g = Drive {
            mount: p("G:/"),
            free: 1,
            name: "Google Drive".into(),
            format: "FAT32".into(),
            spinning: false,
            removable: false,
        };
        assert_eq!(
            cloud(&p("G:/x"), none, Some(&g)),
            Some("Google Drive".into())
        );
    }

    #[test]
    fn a_folder_is_within_itself_and_not_within_one_whose_name_starts_the_same() {
        assert!(within(Path::new("/a/b"), Path::new("/a/b/")));
        assert!(within(Path::new("/a/b/c"), Path::new("/a/b")));
        assert!(!within(Path::new("/a/bc"), Path::new("/a/b")));
    }
}
