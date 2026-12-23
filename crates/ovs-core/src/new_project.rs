//! A new project in one step: a free name and folder where the person's projects are ([`suggest`]), and one made of
//! files, in the shape and at the rate of the first video, laid one after another ([`look`], [`fill`]).
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures::StreamExt;
use ovs_media::{MediaError, MediaKind, Probe};
use ovs_project::{Actor, AssetKind, CreateProjectOpts, DEFAULT_TRANSFORM, TrackKind};
use serde_json::{Map, Value, json};

use crate::errors::{ApiError, ApiResult};
use crate::import::import_media_batch;
use crate::recent::{RecentProject, Seen, same_dir};
use crate::service::ProjectService;

/// How many projects back say where the person's projects are.
const LATELY: usize = 10;
/// How many files are looked at together.
const AT_ONCE: usize = 4;
/// How long a picture stays (the studio's `IMAGE_SECONDS`).
const PICTURE_SECS: f64 = 5.0;
/// The longest side of a project (the studio's New project takes no more).
const MAX_SIDE: u32 = 8192;

/// The folder of the person's own videos: `OVS_VIDEOS` (the desktop app gives the system's), else `Videos` (`Movies`
/// on a Mac) in their home.
fn videos() -> PathBuf {
    let given = std::env::var_os("OVS_VIDEOS").filter(|v| !v.is_empty());
    given.map(PathBuf::from).unwrap_or_else(|| {
        let name = if cfg!(target_os = "macos") {
            "Movies"
        } else {
            "Videos"
        };
        std::env::home_dir().unwrap_or_default().join(name)
    })
}

/// The folder that holds most of the last projects that are still there (of two, the one used last); without any, a
/// folder of OVS's own in `videos`.
fn parent(list: &[RecentProject], seen: &[Option<Seen>], videos: &Path) -> PathBuf {
    let mut folders: Vec<(String, usize)> = vec![];
    let there = list
        .iter()
        .zip(seen)
        .filter(|(_, s)| s.as_ref().is_some_and(|s| s.exists));
    for (p, _) in there.take(LATELY) {
        let Some(of) = Path::new(&p.dir).parent().filter(|f| f.is_absolute()) else {
            continue;
        };
        let of = of.to_string_lossy().into_owned();
        match folders.iter_mut().find(|(f, _)| same_dir(f, &of)) {
            Some((_, n)) => *n += 1,
            None => folders.push((of, 1)),
        }
    }
    let most = folders.iter().map(|(_, n)| *n).max();
    folders
        .into_iter()
        .find(|(_, n)| Some(*n) == most)
        .map_or_else(|| videos.join("Open VFX Studio"), |(f, _)| f.into())
}

/// `name` as a folder can be called on every system.
fn folder_name(name: &str) -> String {
    let plain: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .take(80)
        .collect();
    let plain = plain.trim().trim_end_matches(['.', ' ']);
    // Names Windows keeps for devices, whatever follows the dot.
    let stem = plain
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    match plain {
        "" => "Video".into(),
        p if device => format!("{p}-"),
        p => p.into(),
    }
}

/// A new project's name and folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggested {
    pub name: String,
    pub dir: PathBuf,
}

/// `name`, `name 2`…: the first whose folder in `parent` is not there. Blocking.
fn free(parent: &Path, name: &str) -> Suggested {
    let name = match name.trim() {
        "" => "Video",
        n => n,
    };
    let mut n = 1;
    loop {
        let name = match n {
            1 => name.to_string(),
            _ => format!("{name} {n}"),
        };
        // The number is kept when a long name is cut.
        let dir = parent.join(match n {
            1 => folder_name(&name),
            _ => format!(
                "{} {n}",
                folder_name(name.trim_end_matches(&format!(" {n}")))
            ),
        });
        if dir.symlink_metadata().is_err() {
            return Suggested { name, dir };
        }
        n += 1;
    }
}

/// A free name and folder for a new project called `name`, where the person's projects are. Makes nothing. Blocking.
pub fn suggest(list: &[RecentProject], seen: &[Option<Seen>], name: &str) -> Suggested {
    free(&parent(list, seen, &videos()), name)
}

/// A file a project was not made of: `missing`, `folder`, `unreadable`, or `empty` (it plays for no time at all).
#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    pub path: String,
    pub why: &'static str,
}

impl Refused {
    pub fn json(all: &[Refused]) -> Value {
        json!(
            all.iter()
                .map(|r| json!({ "path": r.path, "why": r.why }))
                .collect::<Vec<_>>()
        )
    }
}

/// What the files a project is made of say.
#[derive(Debug)]
pub struct Looked {
    pub used: Vec<String>,
    pub refused: Vec<Refused>,
    pub name: String,
    pub opts: CreateProjectOpts,
}

/// Looks at `files`: which can be used, and the name, shape and rate a project of them gets. 400 `NoUsableFiles` (with
/// `refused`) when none can.
pub async fn look(files: &[String]) -> ApiResult<Looked> {
    let mut once: Vec<String> = vec![];
    for f in files {
        if !once.iter().any(|o| same_dir(o, f)) {
            once.push(f.clone());
        }
    }
    let looks: Vec<_> = once.into_iter().map(look_at).collect();
    let looks: Vec<_> = futures::stream::iter(looks)
        .buffered(AT_ONCE)
        .collect()
        .await;
    let (mut used, mut refused) = (vec![], vec![]);
    for (path, look) in looks {
        match look? {
            Ok(p) => used.push((path, p)),
            Err(why) => refused.push(Refused { path, why }),
        }
    }
    let of = |k: MediaKind| used.iter().find(|(_, p)| p.kind == k);
    let Some((path, first)) = of(MediaKind::Video)
        .or_else(|| of(MediaKind::Image))
        .or(used.first())
    else {
        let names: Vec<&str> = refused.iter().map(|r| r.path.as_str()).collect();
        return Err(ApiError::new(
            axum::http::StatusCode::BAD_REQUEST,
            "NoUsableFiles",
            format!(
                "No video, picture or sound that OVS can read: {}",
                names.join(", ")
            ),
        )
        .with_fields(json!({ "refused": Refused::json(&refused) })));
    };
    let name = Path::new(path).file_stem().unwrap_or_default();
    let name = name.to_string_lossy().into_owned();
    let (width, height) = match (first.kind, first.shown()) {
        (MediaKind::Video, Some(size)) => frame_of(size),
        (MediaKind::Image, Some(size)) => shape_of(size),
        _ => (1920, 1080),
    };
    let fps = match first.kind {
        MediaKind::Video => rate_of(first.fps, first.vfr),
        _ => 30.0,
    };
    Ok(Looked {
        name,
        opts: CreateProjectOpts {
            fps: Some(fps),
            width: Some(width.into()),
            height: Some(height.into()),
        },
        used: used.into_iter().map(|(p, _)| p).collect(),
        refused,
    })
}

/// The file and what it is, or why it cannot be used; an error when nothing can be looked at (ffprobe is not there).
async fn look_at(path: String) -> (String, ApiResult<Result<Probe, &'static str>>) {
    let at = PathBuf::from(&path);
    let found = match tokio::fs::metadata(&at).await {
        Err(_) => Err("missing"),
        Ok(m) if m.is_dir() => Err("folder"),
        Ok(_) => match ovs_media::probe(&at).await {
            Err(e @ MediaError::MissingTool { .. }) => return (path, Err(e.into())),
            Err(_) => Err("unreadable"),
            Ok(p) if p.kind != MediaKind::Image && p.duration_sec <= 0.0 => Err("empty"),
            Ok(p) => Ok(p),
        },
    };
    (path, Ok(found))
}

/// A video's size as a project's: even sides, none over [`MAX_SIDE`].
fn frame_of((w, h): (u32, u32)) -> (u32, u32) {
    let by = (f64::from(MAX_SIDE) / f64::from(w.max(h))).min(1.0);
    let even = |v: u32| (((f64::from(v) * by) as u32) / 2 * 2).max(2);
    (even(w), even(h))
}

/// The usual size nearest to a picture's shape: photos have many more pixels than a video.
fn shape_of((w, h): (u32, u32)) -> (u32, u32) {
    match f64::from(w) / f64::from(h.max(1)) {
        r if r > 1.2 => (1920, 1080),
        r if r < 1.0 / 1.2 => (1080, 1920),
        _ => (1080, 1080),
    }
}

/// The rate of a project made of a video at `fps`: its own when it is steady, the usual one just above when it is not
/// (phones, screen recordings). A slow-motion rate is halved until a screen shows every frame; a very low one is
/// doubled, so titles and moves do not stutter.
fn rate_of(fps: Option<f64>, vfr: bool) -> f64 {
    const NTSC: [f64; 3] = [24000.0 / 1001.0, 30000.0 / 1001.0, 60000.0 / 1001.0];
    let Some(mut f) = fps.filter(|f| f.is_finite() && *f >= 5.0) else {
        return 30.0;
    };
    while f > 61.0 {
        f /= 2.0;
    }
    if vfr {
        if f < 23.0 {
            return 30.0;
        }
        return [24.0, 25.0, 30.0, 50.0, 60.0]
            .into_iter()
            .find(|r| f <= r * 1.02)
            .unwrap_or(60.0);
    }
    f *= (23.0 / f).ceil().max(1.0);
    let near = |r: &f64| (f - r).abs() < 0.005;
    NTSC.into_iter()
        .chain([f.round()])
        .find(near)
        .unwrap_or((f * 1000.0).round() / 1000.0)
}

/// Brings `files` into the open project (`dir`) and lays them on its timeline, in one undoable step: videos and
/// pictures one after another, sounds one after another under them, both from the start.
pub async fn fill(
    svc: &Arc<ProjectService>,
    dir: &Path,
    files: &[String],
    actor: &Actor,
) -> ApiResult<()> {
    let (_, state) = svc.require_in(dir)?;
    let seq = &state.sequences[&state.project.main_sequence];
    let fps = state.project.fps;
    let track = |k: TrackKind| seq.tracks.iter().find(|t| t.kind == k).map(|t| &t.id);
    let (pictures, sounds) = (track(TrackKind::Video), track(TrackKind::Audio));
    let brought: Mutex<Vec<(String, AssetKind, i64)>> = Mutex::default();
    let take = |_: usize, a: &ovs_project::Asset| {
        let long = match a.kind {
            AssetKind::Image => (PICTURE_SECS * fps).round() as i64,
            _ => a.duration_frames.max(1),
        };
        let mut b = brought.lock().unwrap_or_else(|e| e.into_inner());
        b.push((a.id.clone(), a.kind, long));
        Map::new()
    };
    let lay = || {
        let (mut picture, mut sound) = (0, 0);
        let brought = brought.lock().unwrap_or_else(|e| e.into_inner());
        brought
            .iter()
            .filter_map(|(id, kind, long)| {
                let (track, at) = match kind {
                    AssetKind::Audio => (sounds?, &mut sound),
                    _ => (pictures?, &mut picture),
                };
                let start = *at;
                *at += long;
                Some(json!({ "op": "addItem", "sequence": seq.id, "track": track, "item": {
                    "type": "clip", "asset": id, "start": start, "in": 0, "out": long, "volumeDb": 0,
                    "transform": DEFAULT_TRANSFORM,
                } }))
            })
            .collect()
    };
    import_media_batch(svc, Some(dir), files, actor, None, take, lay).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn was(dir: &str) -> RecentProject {
        RecentProject {
            dir: dir.into(),
            ..Default::default()
        }
    }
    fn there(yes: bool) -> Option<Seen> {
        Some(Seen {
            exists: yes,
            ..Default::default()
        })
    }
    fn root() -> &'static str {
        if cfg!(windows) { "C:/" } else { "/" }
    }

    #[test]
    fn new_projects_go_where_most_of_the_last_ones_are() {
        let r = root();
        let list: Vec<_> = ["films/a", "Downloads/x", "Films/b", "films/c"]
            .iter()
            .map(|d| was(&format!("{r}{d}")))
            .collect();
        let films = PathBuf::from(format!("{r}films"));
        let v = Path::new("v");
        // Case tells folders apart where the system does; two of three either way.
        assert_eq!(parent(&list, &vec![there(true); 4], v), films);
        // One gone, one whose drive does not answer.
        let seen = [None, there(true), there(false), there(false)];
        assert_eq!(
            parent(&list, &seen, v),
            PathBuf::from(format!("{r}Downloads"))
        );
        // As many in each: the one used last.
        assert_eq!(parent(&list[..2], &vec![there(true); 2], v), films);
        assert_eq!(parent(&[], &[], v), Path::new("v/Open VFX Studio"));
    }

    #[test]
    fn a_folder_is_called_what_every_system_takes() {
        assert_eq!(folder_name(" 내 영상: 1? "), "내 영상- 1-");
        assert_eq!(folder_name("..."), "Video");
        assert_eq!(folder_name("Trip. ."), "Trip");
        assert_eq!(folder_name("nul"), "nul-");
        assert_eq!(folder_name("Com1.mp4"), "Com1.mp4-");
        assert_eq!(folder_name("Company"), "Company");
        assert_eq!(folder_name(&"가".repeat(300)).chars().count(), 80);
    }

    #[test]
    fn a_long_name_keeps_its_number() {
        let tmp = std::env::temp_dir().join(format!("ovs new project {}", std::process::id()));
        let long = "가".repeat(80);
        std::fs::create_dir_all(tmp.join(&long)).unwrap();
        let s = free(&tmp, &long);
        assert_eq!(s.dir, tmp.join(format!("{long} 2")));
        assert_eq!(s.name, format!("{long} 2"));
        assert_eq!(free(&tmp, " ").name, "Video");
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn the_rate_is_the_videos_own_or_the_usual_one_nearest() {
        let steady = |f: f64| rate_of(Some(f), false);
        assert_eq!(steady(25.0), 25.0);
        assert_eq!(steady(30000.0 / 1001.0), 30000.0 / 1001.0);
        assert_eq!(steady(29.97), 30000.0 / 1001.0);
        assert_eq!(steady(48.0), 48.0);
        assert_eq!(steady(120000.0 / 1001.0), 60000.0 / 1001.0);
        assert_eq!(steady(240.0), 60.0);
        assert_eq!(steady(100.0), 50.0);
        assert_eq!(
            (steady(15.0), steady(12.0), steady(10.0)),
            (30.0, 24.0, 30.0)
        );
        let uneven = |f: f64| rate_of(Some(f), true);
        assert_eq!((uneven(29.83), uneven(30.02)), (30.0, 30.0));
        assert_eq!(
            (uneven(27.1), uneven(56.0), uneven(118.4)),
            (30.0, 60.0, 60.0)
        );
        assert_eq!((uneven(7.5), uneven(24.1)), (30.0, 24.0));
        assert_eq!((rate_of(None, false), steady(1.0)), (30.0, 30.0));
    }

    #[test]
    fn a_videos_size_is_the_projects_and_a_photos_only_says_the_shape() {
        assert_eq!(frame_of((1080, 1920)), (1080, 1920));
        assert_eq!(frame_of((1081, 607)), (1080, 606));
        assert_eq!(frame_of((16384, 8192)), (8192, 4096));
        assert_eq!(shape_of((6000, 4000)), (1920, 1080));
        assert_eq!(shape_of((3024, 4032)), (1080, 1920));
        assert_eq!(shape_of((1000, 1100)), (1080, 1080));
    }
}
