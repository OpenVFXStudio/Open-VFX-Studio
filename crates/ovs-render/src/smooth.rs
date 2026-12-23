//! Smooth slow motion (`Clip.smooth`): where a clip plays slower than its footage, a picture for every frame of the
//! timeline: the file's own where it has one there (a recording of 120 frames a second in a project of 30), and one a model
//! made between two of them where it has none (ovs-core `smooth.rs`; OVS brings no model).
//!
//! What was made is kept with the project like cleaned sound ([`crate::clean`]), one file for what the clip shows and a
//! second on both sides: `<project>/media/smooth/<source, speed, where it starts, frame rate>/<model>/<from>_<to>.mkv`. It is
//! counted in the speed's own frames (a clip shows them from its `speedCut` on), so a trim, a split or a move costs nothing,
//! and is slowed and turned round already: whatever reads it reads a plain clip.
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use ovs_project::{Asset, AssetKind, ClipItem, SpeedMap, State, TimeMap};
use serde::{Deserialize, Serialize};

use crate::compose::graph::SpeedFiles;
use crate::js::js_num;
use crate::scene::sha;

/// The folder of the ones no model was needed for.
pub const OWN: &str = "own";
/// Of the way from one picture to the next: nearer than this to one of them, that one is shown.
const NEAR: f64 = 0.1;
/// Seconds between two pictures of a file over which it stood still (a recording of a screen): nothing moves in between.
const STILL: f64 = 0.2;
/// Slower than this counts as slow.
const PLAIN: f64 = 1.0 - 1e-9;

/// A smooth file: its frame `j` is frame `from + j` of the clip's speed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Smoothed {
    pub file: String,
    pub from: i64,
}

/// What a frame shows, by the place in a list of the file's own pictures.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shows {
    Own(usize),
    /// Between this one and the next, that much of the way (above 0, below 1).
    Between(usize, f64),
}

/// A slowed clip as its smooth file is made and found.
#[derive(Debug, Clone)]
pub struct SmoothReq {
    pub src: PathBuf,
    /// Its map from the speed's first frame.
    map: SpeedMap,
    tm: TimeMap,
    pub fps: f64,
    /// The frames there are of its source.
    end: i64,
    /// The speed frames it shows, those of its transitions among them.
    pub needed: (i64, i64),
}

impl SmoothReq {
    /// What `clip` needs to play smoothly, whether it is asked to or not. None for one that cannot: a sound, a picture, one
    /// with see-through parts, one that is nowhere slower than its footage.
    pub fn of(state: &State, clip: &ClipItem, project_dir: &str) -> Option<SmoothReq> {
        let a = state.project.assets.get(&clip.asset)?;
        let shown = ovs_project::cuts::picture_span(state, clip);
        let end = a.duration_frames.max(clip.out);
        SmoothReq::over(a, state, clip.speed_map()?, shown, end, project_dir)
    }

    /// The same for a clip of `a` with `map` that shows its frames `shown`, counted from its start; `end`: the frames there are
    /// of `a`.
    pub fn over(
        a: &Asset,
        state: &State,
        map: SpeedMap,
        shown: (i64, i64),
        end: i64,
        project_dir: &str,
    ) -> Option<SmoothReq> {
        if a.kind != AssetKind::Video || a.alpha == Some(true) || shown.1 <= shown.0 {
            return None;
        }
        let needed = (map.cut.checked_add(shown.0)?, map.cut.checked_add(shown.1)?);
        let map = SpeedMap { cut: 0, ..map };
        let tm = map.try_prepare().ok()?;
        let r = SmoothReq {
            src: PathBuf::from(crate::join_path(project_dir, &a.path)),
            map,
            tm,
            fps: state.project.fps,
            end,
            needed,
        };
        r.slow().then_some(r)
    }

    /// Whether `other` is the same file at the same speed: what is made for the one is good for the other.
    pub fn same_map(&self, other: &SmoothReq) -> bool {
        self.src == other.src && self.map == other.map && self.end == other.end
    }

    /// [`SmoothReq::of`] a clip that is smooth.
    pub fn on(state: &State, clip: &ClipItem, project_dir: &str) -> Option<SmoothReq> {
        clip.smooth
            .is_some()
            .then(|| SmoothReq::of(state, clip, project_dir))
            .flatten()
    }

    fn slow(&self) -> bool {
        match &self.map.speed {
            ovs_project::Keyed::Num(v) => v.abs() < PLAIN,
            _ => (self.needed.0..self.needed.1).any(|m| rate(&self.tm, m as f64) < PLAIN),
        }
    }

    pub fn reverse(&self) -> bool {
        self.tm.reverse()
    }

    /// The frame of the source, with its fraction, that speed frame `m` shows.
    fn place(&self, m: i64) -> f64 {
        place(&self.tm, m as f64).clamp(0.0, (self.end - 1).max(0) as f64 + 0.999)
    }

    /// What is made when some of it is missing: a second more on both sides, as far as there is footage.
    pub fn wanted(&self) -> (i64, i64) {
        let more = (self.fps.round() as i64).max(1);
        let there = |m: i64| {
            let p = self.tm.key_time(m as f64);
            p > -1e-9 && p < self.end as f64
        };
        let (mut from, mut to) = self.needed;
        while self.needed.0 - from < more && there(from - 1) {
            from -= 1;
        }
        while to - self.needed.1 < more && there(to) {
            to += 1;
        }
        (from, to)
    }

    /// The seconds of the source that speed frames `from..to` show.
    pub fn seconds(&self, (from, to): (i64, i64)) -> (f64, f64) {
        let (a, b) = (self.place(from), self.place(to - 1));
        (a.min(b) / self.fps, a.max(b) / self.fps)
    }

    /// What each of the speed frames `from..to` shows of the pictures at `times` ([`ovs_media::picture_times`] over
    /// [`SmoothReq::seconds`]). Where the clip is not slow it shows what it would show otherwise.
    pub fn plan(&self, (from, to): (i64, i64), times: &[f64]) -> Vec<Shows> {
        // The last one that `is` holds for; the first where it holds for none.
        let last = |is: &dyn Fn(f64) -> bool| times.partition_point(|t| is(*t)).max(1) - 1;
        (from..to)
            .map(|m| {
                let rate = rate(&self.tm, m as f64);
                if rate >= PLAIN {
                    let line = self.place(m).floor();
                    // As the project's frame grid takes them.
                    return Shows::Own(last(&|t| (t * self.fps + 0.5 + 1e-4).floor() <= line));
                }
                let at = self.place(m) / self.fps;
                let i = last(&|t| t <= at + 1e-6);
                let Some(next) = times.get(i + 1) else {
                    return Shows::Own(i);
                };
                let gap = next - times[i];
                let t = (at - times[i]) / gap.max(1e-9);
                if gap > STILL || t < NEAR {
                    Shows::Own(i)
                } else if t > 1.0 - NEAR {
                    Shows::Own(i + 1)
                } else if rate / self.fps >= 0.99 * gap {
                    // Every picture is another one of the file's.
                    Shows::Own(if t < 0.5 { i } else { i + 1 })
                } else {
                    Shows::Between(i, (t * 1e4).round() / 1e4)
                }
            })
            .collect()
    }

    /// Where what was made for this source at this speed is kept, a folder for each model.
    pub fn folder(&self, project_dir: &Path) -> io::Result<PathBuf> {
        Ok(folders(project_dir).join(name(
            &crate::clean::content(&self.src)?,
            &self.map,
            self.fps,
        )))
    }

    /// The file that has all the clip shows; of several the one made last.
    pub fn find(&self, project_dir: &Path) -> io::Result<Option<Smoothed>> {
        let mut all = vec![];
        for by in std::fs::read_dir(self.folder(project_dir)?)
            .into_iter()
            .flatten()
            .flatten()
        {
            for f in std::fs::read_dir(by.path()).into_iter().flatten().flatten() {
                let Some((from, to)) = span_of(&f.path()) else {
                    continue;
                };
                if from <= self.needed.0 && self.needed.1 <= to && ovs_disk::has_bytes(&f.path()) {
                    all.push((f.metadata()?.modified()?, from, f.path()));
                }
            }
        }
        Ok(all.into_iter().max().map(|(_, from, file)| Smoothed {
            file: file.to_string_lossy().into_owned(),
            from,
        }))
    }
}

/// Frames of the footage that pass from speed frame `m` to the next.
fn rate(tm: &TimeMap, m: f64) -> f64 {
    (tm.dist(m + 1.0) - tm.dist(m)).abs()
}

/// The frame of the source a smooth clip shows at `t` of its map, with its fraction where the clip is slow.
pub fn place(tm: &TimeMap, t: f64) -> f64 {
    let passed = (tm.key_time(t + 1.0) - tm.key_time(t)).abs();
    if passed < PLAIN {
        tm.key_time(t)
    } else {
        tm.shown_frame(t) as f64
    }
}

/// `<project>/media/smooth`.
pub fn folders(project_dir: &Path) -> PathBuf {
    project_dir.join("media").join("smooth")
}

/// The name of the folder for the source with `content` at `map`'s speed from its start.
pub fn name(content: &str, map: &SpeedMap, fps: f64) -> String {
    let speed = serde_json::to_string(&map.speed).unwrap_or_default();
    let key = sha(&[
        b"smooth-1",
        content.as_bytes(),
        speed.as_bytes(),
        map.from.to_string().as_bytes(),
        js_num(fps).as_bytes(),
    ]);
    key[..24.min(key.len())].to_string()
}

/// The name of a file of speed frames `from..to`.
pub fn file_name((from, to): (i64, i64)) -> String {
    format!("{from}_{to}.mkv")
}

/// The speed frames a file is named for.
pub fn span_of(file: &Path) -> Option<(i64, i64)> {
    if file.extension()? != "mkv" {
        return None;
    }
    let (from, to) = file.file_stem()?.to_str()?.split_once('_')?;
    Some((from.parse().ok()?, to.parse().ok()?))
}

/// The smooth file `clip` plays, when it is smooth and it has been made.
pub fn smoothed(state: &State, clip: &ClipItem, project_dir: &Path) -> Option<Smoothed> {
    SmoothReq::on(state, clip, &project_dir.to_string_lossy())?
        .find(project_dir)
        .ok()?
}

/// The smooth files of the clips `layers` show, for [`GraphOptions::speed_files`](crate::GraphOptions): those that have been
/// made. Blocking.
pub fn files_of(
    state: &State,
    layers: &[crate::Layer],
    project_dir: &Path,
) -> HashMap<String, SpeedFiles> {
    let clips = (state.sequences.values())
        .flat_map(|q| q.tracks.iter().flat_map(|t| &t.items))
        .filter_map(|i| match i {
            ovs_project::Item::Clip(c) if c.smooth.is_some() => Some(c),
            _ => None,
        });
    clips
        .filter(|c| layers.iter().any(|l| l.item_id == c.id))
        .filter_map(|c| {
            let smooth = Some(smoothed(state, c, project_dir)?);
            let files = SpeedFiles {
                smooth,
                ..SpeedFiles::default()
            };
            Some((c.id.clone(), files))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ovs_project::Keyed;

    fn req(speed: f64, from: i64, needed: (i64, i64)) -> SmoothReq {
        let map = SpeedMap {
            speed: Keyed::Num(speed),
            from,
            cut: 0,
        };
        SmoothReq {
            src: "a.mp4".into(),
            tm: map.try_prepare().unwrap(),
            map,
            fps: 30.0,
            end: 300,
            needed,
        }
    }

    fn at(fps: f64, n: usize) -> Vec<f64> {
        (0..n).map(|k| k as f64 / fps).collect()
    }

    use Shows::{Between, Own};

    #[test]
    fn half_speed_shows_every_picture_and_one_between() {
        let r = req(0.5, 10, (0, 6));
        assert_eq!(
            r.plan((0, 5), &at(30.0, 300)),
            [
                Own(10),
                Between(10, 0.5),
                Own(11),
                Between(11, 0.5),
                Own(12)
            ]
        );
        // The footage ends: its last picture stands.
        let r = req(0.5, 298, (0, 4));
        assert_eq!(r.plan((0, 4), &at(30.0, 300))[2..], [Own(299), Own(299)]);
    }

    #[test]
    fn a_fast_recording_shows_its_own_pictures_and_needs_no_model() {
        let times = at(120.0, 1200);
        let r = req(0.25, 10, (0, 8));
        let own: Vec<Shows> = (40..46).map(Own).collect();
        assert_eq!(r.plan((0, 6), &times), own);
        // At 30 % the pictures of the file are still nearer to each other than those shown.
        assert!((req(0.3, 10, (0, 30)).plan((0, 30), &times).iter()).all(|s| matches!(s, Own(_))));
        // At 10 % they are not.
        let r = req(0.1, 0, (0, 30)).plan((0, 5), &times);
        assert_eq!(
            r,
            [
                Own(0),
                Between(0, 0.4),
                Between(0, 0.8),
                Between(1, 0.2),
                Between(1, 0.6)
            ]
        );
    }

    #[test]
    fn a_reversed_clip_goes_back_from_its_last_picture() {
        let r = req(-0.5, 20, (0, 4));
        assert_eq!(
            r.plan((0, 4), &at(30.0, 300)),
            [Own(19), Between(18, 0.5), Own(18), Between(17, 0.5)]
        );
        assert_eq!(r.seconds((0, 4)), (17.5 / 30.0, 19.0 / 30.0));
    }

    #[test]
    fn where_nothing_was_recorded_nothing_moves() {
        // A picture stands for a second, then thirty a second again.
        let mut times = vec![0.0];
        times.extend((0..30).map(|k| 1.0 + k as f64 / 30.0));
        let p = req(0.5, 0, (0, 64)).plan((0, 64), &times);
        assert!(p[..60].iter().all(|s| *s == Own(0)), "{p:?}");
        assert_eq!(p[60..63], [Own(1), Between(1, 0.5), Own(2)]);
    }

    #[test]
    fn a_ramp_that_gets_fast_shows_there_what_it_showed_before() {
        let keys: Keyed = serde_json::from_value(serde_json::json!({ "keys": [
            { "f": 0, "v": 0.5, "ease": "hold" }, { "f": 4, "v": 2.0 }
        ]}))
        .unwrap();
        let map = SpeedMap {
            speed: keys,
            from: 0,
            cut: 0,
        };
        let r = SmoothReq {
            tm: map.try_prepare().unwrap(),
            map,
            ..req(0.5, 0, (0, 8))
        };
        assert_eq!(
            r.plan((0, 7), &at(24.0, 300)),
            [
                Own(0),
                Between(0, 0.4),
                Between(0, 0.8),
                Between(1, 0.2),
                // Frames 2, 4 and 6 of the project's 30, of a film of 24.
                Own(1),
                Own(3),
                Own(5)
            ]
        );
    }

    #[test]
    fn a_second_more_is_made_where_there_is_footage() {
        assert_eq!(req(0.5, 10, (0, 40)).wanted(), (-20, 70));
        assert_eq!(req(0.5, 10, (0, 570)).wanted(), (-20, 580));
        assert_eq!(req(-0.5, 20, (0, 30)).wanted(), (-30, 39));
    }

    #[test]
    fn a_file_says_what_it_holds() {
        let of = |f: &str| span_of(Path::new(f));
        assert_eq!(of("x/-20_70.mkv"), Some((-20, 70)));
        assert_eq!(of(&file_name((-3, 9))), Some((-3, 9)));
        assert_eq!((of("-20_70.mp4"), of("a_b.mkv")), (None, None));
    }
}
