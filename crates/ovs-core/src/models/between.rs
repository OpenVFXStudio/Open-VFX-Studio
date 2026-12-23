//! `frames-between`: the job Smooth asks a model for (`crate::smooth`), one of [`super::contract`]'s (spec:
//! Open-VFX-Studio-dev specs/2026-12-23-job-frames-between.md). OVS ships no model for it. Checked when the recipe comes in, at
//! its try run and at every run after. The words an agent reads are in `playbooks/guide/models.md`, "A model for one of OVS's
//! tools": keep the two alike.
//!
//! In: `video` (real frames of a file, RGB without loss) and `between`, `[[a, t], ...]` as JSON: a picture between frame `a`
//! and the next, `t` of the way. Out: one video of the same size, a frame for each of them, in their order.
use std::path::{Path, PathBuf};

use ovs_media::{PicturesOut, Pixels};
use serde_json::{Map, Value, json};

use super::Models;
use super::contract::does;
use super::pictures::{self, FRAMES, VIDEO};
use super::recipe::{Input, Recipe};
use crate::jobs::{JobCtx, JobError};
use crate::vfx::unless_cancelled;

pub const BETWEEN: &str = "frames-between";
const WHICH: &str = "between";
/// The most pictures asked for at once.
pub const MOST_ASKED: usize = 960;

/// Checks the form of a recipe that names the job.
pub fn check(r: &Recipe) -> Result<(), String> {
    if !does(r, BETWEEN) {
        return Ok(());
    }
    check_form(r).map_err(|what| {
        format!(
            "a {BETWEEN} recipe {what} (get_guide(\"models\"), \"A model for one of OVS's tools\")"
        )
    })
}

fn check_form(r: &Recipe) -> Result<(), String> {
    if r.output != "video" || r.kind != "video" {
        return Err("has kind and output \"video\"".into());
    }
    if !pictures::takes_video(r, VIDEO) {
        return Err(format!(
            "has an input {{id: {VIDEO:?}, type: \"asset\"}} that accepts video"
        ));
    }
    if !r.inputs.iter().any(|i| i.id == WHICH && i.kind == "text") {
        return Err(format!(
            "has an input {{id: {WHICH:?}, type: \"text\"}}: the pictures wanted, as JSON [[a, t], ...]"
        ));
    }
    let few = |i: &&Input| {
        i.id == FRAMES
            && (i.kind != "integer"
                || i.max.is_some_and(|m| m < 2.0)
                || i.min.is_some_and(|m| m > 2.0))
    };
    if r.inputs.iter().any(|i| few(&i)) {
        return Err(
            "has \"frames\" as an integer: how many frames the video has, 2 or more; its max is the most the model takes at once"
                .into(),
        );
    }
    match pictures::needs_more(r, &[VIDEO, WHICH]) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// The example of a recipe whose try run is OVS's own: what the agent gave, with OVS's inputs named.
pub fn example(recipe: &Value, given: &Map<String, Value>) -> Map<String, Value> {
    let mut e = given.clone();
    if (recipe["capabilities"].as_array()).is_some_and(|c| c.iter().any(|c| c == BETWEEN)) {
        e.insert(VIDEO.into(), json!("made by OVS"));
        e.insert(WHICH.into(), json!("[[0, 0.5]]"));
        if (recipe["inputs"].as_array()).is_some_and(|i| i.iter().any(|i| i["id"] == FRAMES)) {
            e.insert(FRAMES.into(), json!(2));
        }
    }
    e
}

/// Has `r` make the pictures `between` those of `video` (`frames` of them, of `size`): one video, a frame for each. Its files
/// go to `out`, an empty folder of the caller's.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    video: &Path,
    (size, frames): ((u32, u32), usize),
    between: &[(usize, f64)],
    out: &Path,
    span: (f64, f64),
) -> Result<PathBuf, JobError> {
    let which = Value::from(between.iter().map(|b| json!(b)).collect::<Vec<_>>());
    let mut given = Map::from_iter([(WHICH.into(), json!(which.to_string()))]);
    if r.inputs.iter().any(|i| i.id == FRAMES) {
        given.insert(FRAMES.into(), json!(frames));
    }
    let wants = pictures::Wants {
        job: BETWEEN,
        size,
        frames: between.len(),
    };
    pictures::run_job(m, ctx, r, &wants, given, &[(VIDEO, video)], out, span).await
}

/// The try run's picture: a patterned card goes over a patterned wall that stands still, this far a frame, so that a quarter
/// of the way is a whole number of pixels.
const SIZE: (u32, u32) = (480, 320);
const STEP: (i32, i32) = (12, 4);
const FRAMES_TRIED: usize = 12;
/// Pairs nothing is asked of.
const LEFT_OUT: [usize; 2] = [3, 7];
const CARD: (i32, i32) = (110, 80);
/// How far from its place the card is looked for.
const FAR: i32 = 14;
/// The last try's: both sides odd.
const ODD: (u32, u32) = (479, 319);

/// The card's left top `quarters` of a frame after the first.
fn place(quarters: i32) -> (i32, i32) {
    (60 + STEP.0 * quarters / 4, 60 + STEP.1 * quarters / 4)
}

/// The card's pixel: squares of two colours, and a light one that says which way round it is and where it begins.
fn card(u: i32, v: i32) -> [u8; 3] {
    if (18..50).contains(&u) && (12..34).contains(&v) {
        [250, 240, 120]
    } else if (u.div_euclid(13) + v.div_euclid(13)) % 2 == 0 {
        [60, 150, 245]
    } else {
        [25, 70, 190]
    }
}

fn wall(x: i32, y: i32) -> [u8; 3] {
    let c = pictures::wall(x, y);
    if (x / 24 + y / 24) % 2 == 0 {
        c
    } else {
        c.map(|v| v / 3 * 2)
    }
}

fn picture(quarters: i32, (w, h): (u32, u32)) -> Vec<u8> {
    let (cx, cy) = place(quarters);
    let on = |x: i32, y: i32| (cx..cx + CARD.0).contains(&x) && (cy..cy + CARD.1).contains(&y);
    (0..h as i32)
        .flat_map(|y| (0..w as i32).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            if on(x, y) {
                card(x - cx, y - cy)
            } else {
                wall(x, y)
            }
        })
        .collect()
}

/// The try's picture, for the scripted models of the tests.
#[doc(hidden)]
pub fn tried(quarters: i32, size: (u32, u32)) -> Vec<u8> {
    picture(quarters, size)
}

/// How far the pictures of a model are from the true ones.
#[derive(Default)]
struct Off {
    /// Pixels the card is from its place, summed, and the pictures there were.
    px: (f64, u32),
    /// (summed difference, values) on the wall, clear of the card.
    wall: (u64, u64),
}

impl Off {
    fn add(&mut self, quarters: i32, got: &[u8], (w, h): (u32, u32)) {
        let (cx, cy) = place(quarters);
        let at = |x: i32, y: i32| {
            let i = (y * w as i32 + x) as usize * 3;
            [got[i], got[i + 1], got[i + 2]]
        };
        let far = |a: [u8; 3], b: [u8; 3]| -> u64 {
            a.iter().zip(b).map(|(a, b)| u64::from(a.abs_diff(b))).sum()
        };
        // Where the card fits best, looked at every other pixel.
        let fits = |dx: i32, dy: i32| -> u64 {
            let line = |v: i32| (0..CARD.0).step_by(2).map(move |u| (u, v));
            ((0..CARD.1).step_by(2).flat_map(line))
                .map(|(u, v)| far(at(cx + dx + u, cy + dy + v), card(u, v)))
                .sum()
        };
        let best = (-FAR..=FAR)
            .flat_map(|dy| (-FAR..=FAR).map(move |dx| (dx, dy)))
            .min_by_key(|(dx, dy)| (fits(*dx, *dy), dx * dx + dy * dy));
        let (dx, dy) = best.unwrap_or((FAR, FAR));
        self.px = (
            self.px.0 + f64::from(dx * dx + dy * dy).sqrt(),
            self.px.1 + 1,
        );
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let near = (cx - 24..cx + CARD.0 + 24).contains(&x)
                    && (cy - 24..cy + CARD.1 + 24).contains(&y);
                if !near {
                    let off = far(at(x, y), wall(x, y));
                    self.wall = (self.wall.0 + off, self.wall.1 + 3);
                }
            }
        }
    }

    fn judged(&self) -> Result<Value, String> {
        let px = self.px.0 / f64::from(self.px.1.max(1));
        let wall = self.wall.0 as f64 / self.wall.1.max(1) as f64;
        if wall > 16.0 {
            return Err(format!(
                "in OVS's test picture a wall that stands still came back {wall:.0} of 255 off: check that the colours (RGB) \
                 and the size the model works at are carried back right, and that every frame of the answer is written"
            ));
        }
        if px > 2.0 {
            return Err(format!(
                "in OVS's test picture a card that goes 13 pixels a frame is {px:.1} pixels from its true place on average: each \
                 [a, t] wants the picture t of the way from frame a to frame a + 1, in the order they are listed, not a copy of \
                 one of the two and not both laid over each other"
            ));
        }
        let tenth = |v: f64| (v * 10.0).round() / 10.0;
        Ok(json!({ "offPx": tenth(px), "offWall": tenth(wall) }))
    }
}

/// A moving picture with three pictures wanted between most of its frames, then one of an odd size. The value describes the
/// first for the agent, as `agent::judge`'s does.
pub(super) async fn try_out(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    dir: &Path,
) -> Result<Value, JobError> {
    let n = pictures::most_frames(r)
        .unwrap_or(FRAMES_TRIED)
        .min(FRAMES_TRIED);
    let many: Vec<(usize, i32)> = (0..n - 1)
        .filter(|a| !LEFT_OUT.contains(a))
        .flat_map(|a| [1, 2, 3].map(|q| (a, q)))
        .collect();
    let mut told = json!(null);
    for (i, (size, frames, asked)) in [(SIZE, n, many), (ODD, 2, vec![(0, 2)])]
        .into_iter()
        .enumerate()
    {
        let work = dir.join(format!("{BETWEEN}-{}", i + 1));
        std::fs::create_dir_all(&work).map_err(JobError::failed)?;
        let video = work.join("video.mkv");
        unless_cancelled(ctx, async {
            let mut to =
                PicturesOut::create(&video, size, Pixels::Rgb, 24.0).map_err(JobError::failed)?;
            for k in 0..frames as i32 {
                to.write(&picture(4 * k, size))
                    .await
                    .map_err(JobError::failed)?;
            }
            to.finish().await.map_err(JobError::failed)
        })
        .await?;
        let which: Vec<(usize, f64)> = (asked.iter())
            .map(|(a, q)| (*a, f64::from(*q) / 4.0))
            .collect();
        let at = 0.98 + 0.01 * i as f64;
        let out = work.join("out");
        let of = (size, frames);
        let file = run(m, ctx, r, &video, of, &which, &out, (at, at + 0.01)).await?;
        let off = unless_cancelled(ctx, async {
            let mut from = pictures::pictures_of(&file, size).await?;
            let mut off = Off::default();
            for (a, q) in &asked {
                let Some(got) = from.next().await.map_err(JobError::failed)? else {
                    break;
                };
                let quarters = 4 * *a as i32 + q;
                off = tokio::task::spawn_blocking(move || {
                    off.add(quarters, &got, size);
                    off
                })
                .await
                .map_err(JobError::failed)?;
            }
            Ok(off)
        })
        .await?;
        let mut now = off.judged().map_err(JobError::failed)?;
        if i == 0 {
            now["kind"] = json!("video");
            now["frames"] = json!(asked.len());
            now["files"] = json!([{ "file": file.to_string_lossy() }]);
            told = now;
        }
    }
    Ok(told)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a model gave for `(a, quarters)`.
    fn off(of: impl Fn(i32, i32) -> Vec<u8>) -> Result<Value, String> {
        let mut o = Off::default();
        for a in [0, 5, 10] {
            for q in 1..=3 {
                o.add(4 * a + q, &of(a, q), SIZE);
            }
        }
        o.judged()
    }

    fn mixed(a: &[u8], b: &[u8], t: f64) -> Vec<u8> {
        (a.iter().zip(b))
            .map(|(a, b)| (f64::from(*a) * (1.0 - t) + f64::from(*b) * t).round() as u8)
            .collect()
    }

    #[test]
    fn the_try_tells_a_frame_between_from_every_way_to_get_it_wrong() {
        let v = off(|a, q| picture(4 * a + q, SIZE)).unwrap();
        assert_eq!(v, json!({ "offPx": 0.0, "offWall": 0.0 }));
        // One that knows the middle only and halves once is a little off, and one that is a little darker.
        off(|a, q| {
            picture(4 * a + q, SIZE)
                .iter()
                .map(|v| v / 20 * 19)
                .collect()
        })
        .unwrap();

        let copy = off(|a, _| picture(4 * a, SIZE)).unwrap_err();
        assert!(copy.contains("true place"), "{copy}");
        let nearer = |a, q| picture(4 * (a + i32::from(q > 2)), SIZE);
        assert!(off(nearer).unwrap_err().contains("true place"));
        let laid_over = |a, q| {
            let t = f64::from(q) / 4.0;
            mixed(&picture(4 * a, SIZE), &picture(4 * a + 4, SIZE), t)
        };
        assert!(off(laid_over).unwrap_err().contains("laid over"));
        let backwards = |a, q| picture(4 * a + 4 - q, SIZE);
        assert!(off(backwards).unwrap_err().contains("true place"));
        let swapped = |a, q| -> Vec<u8> {
            (picture(4 * a + q, SIZE).as_chunks::<3>().0.iter())
                .flat_map(|[r, g, b]| [*b, *g, *r])
                .collect()
        };
        assert!(off(swapped).unwrap_err().contains("colours"));
        assert!(off(|_, _| vec![0; 480 * 320 * 3]).is_err());
    }

    #[test]
    fn the_card_stays_in_the_picture() {
        let (x, y) = place(4 * FRAMES_TRIED as i32);
        assert!(x + CARD.0 + FAR < ODD.0 as i32 && y + CARD.1 + FAR < ODD.1 as i32);
    }
}
