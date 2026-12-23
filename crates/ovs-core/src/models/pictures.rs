//! `remove-object`, `cut-out` and `upscale-video`: the jobs the VFX tools ask a model for (`crate::vfx::parts`), three of
//! [`super::contract`]'s (specs: Open-VFX-Studio-dev specs/2026-12-23-jobs-for-vfx-tools.md, 2026-12-23-job-upscale.md). OVS
//! ships a model for the first two (LaMa, BiRefNet), run by its own runner; any other that keeps this contract does as well,
//! checked when the recipe comes in, at its try run and at every run after. The words an agent reads are in
//! `playbooks/guide/models.md`, "A model for one of OVS's tools": keep the two alike.
//!
//! In: `video` (exactly the frames to work on, RGB without loss) and, for `remove-object`, `mask` (white: what goes), for
//! `upscale-video` the `width` and `height` wanted. Out: one video of the same frames: the picture without it, a grey one in
//! which the subject is white, or the same picture in that size.
use std::path::{Path, PathBuf};

use ovs_media::{PicturesIn, PicturesOut, Pixels};
use serde_json::{Map, Value, json};

use super::contract::does;
use super::recipe::{Input, Recipe, check_inputs};
use super::{Models, install};
use crate::jobs::{JobCtx, JobError};
use crate::vfx::unless_cancelled;

pub const REMOVE_OBJECT: &str = "remove-object";
pub const CUT_OUT: &str = "cut-out";
/// Not `upscale`: that is what models for single pictures are listed under in the library.
pub const UPSCALE: &str = "upscale-video";
pub const JOBS: [&str; 3] = [REMOVE_OBJECT, CUT_OUT, UPSCALE];
pub(super) const VIDEO: &str = "video";
const MASK: &str = "mask";
/// The size wanted, for `upscale-video`.
const SIDES: [&str; 2] = ["width", "height"];
/// The longest side a picture is made.
pub const LONGEST: u32 = 4096;
/// How many frames `video` has; its `max` is the most the model takes at once.
pub(super) const FRAMES: &str = "frames";
/// The least a model must take at once: fewer leaves nothing for two parts to share.
const FEWEST: f64 = 5.0;

/// The recipes OVS ships name these jobs as their runners do: the other name of a capability, either way.
pub fn other_name(capability: &str) -> Option<&'static str> {
    match capability {
        REMOVE_OBJECT => Some("inpaint"),
        "inpaint" => Some(REMOVE_OBJECT),
        CUT_OUT => Some("matte"),
        "matte" => Some(CUT_OUT),
        _ => None,
    }
}

/// The one of these jobs that `r` says it does.
pub fn job_of(r: &Recipe) -> Option<&'static str> {
    JOBS.into_iter().find(|j| does(r, j))
}

/// Checks the form of a recipe that names one of the jobs.
pub fn check(r: &Recipe) -> Result<(), String> {
    for job in JOBS.into_iter().filter(|j| does(r, j)) {
        check_as(r, job).map_err(|what| {
            format!(
                "a {job} recipe {what} (get_guide(\"models\"), \"A model for one of OVS's tools\")"
            )
        })?;
    }
    Ok(())
}

fn check_as(r: &Recipe, job: &str) -> Result<(), String> {
    if r.output != "video" || r.kind != "video" {
        return Err("has kind and output \"video\"".into());
    }
    let ours: &[&str] = if job == REMOVE_OBJECT {
        &[VIDEO, MASK]
    } else {
        &[VIDEO]
    };
    if let Some(id) = ours.iter().find(|id| !takes_video(r, id)) {
        return Err(format!(
            "has an input {{id: {id:?}, type: \"asset\"}} that accepts video"
        ));
    }
    if let Some(i) = r.inputs.iter().find(|i| i.id == FRAMES)
        && (i.kind != "integer"
            || i.max.is_some_and(|m| m < FEWEST)
            || i.min.is_some_and(|m| m > 1.0))
    {
        return Err(
            "has \"frames\" as an integer: how many frames the video has, 1 or more; its max (5 or more) is the most the model \
             takes at once"
                .into(),
        );
    }
    let sides: &[&str] = if job == UPSCALE { &SIDES } else { &[] };
    for side in sides {
        let any = |i: &Input| {
            i.id == *side
                && i.kind == "integer"
                && i.min.is_none_or(|m| m <= 64.0)
                && i.max.is_none_or(|m| m >= f64::from(LONGEST))
        };
        if !r.inputs.iter().any(any) {
            return Err(format!(
                "has an input {{id: {side:?}, type: \"integer\"}}, the {side} of the picture wanted, up to {LONGEST} (a model with \
                 sizes of its own scales to it in the adapter)"
            ));
        }
    }
    needs_more(r, &[ours, sides].concat()).map_or(Ok(()), Err)
}

/// Whether `r` takes a video as its input `id`.
pub(super) fn takes_video(r: &Recipe, id: &str) -> bool {
    r.inputs.iter().any(|i| {
        i.id == id
            && i.kind == "asset"
            && (i.accepts.is_empty() || i.accepts.iter().any(|a| a == "video"))
    })
}

/// What is wrong with an input besides `ours` that OVS would not know what to give.
pub(super) fn needs_more(r: &Recipe, ours: &[&str]) -> Option<String> {
    let other = |i: &&Input| {
        i.required && i.default.is_none() && i.id != FRAMES && !ours.contains(&i.id.as_str())
    };
    r.inputs.iter().find(other).map(|i| {
        format!(
            "needs no other input that has no default, as OVS runs it by itself: {:?}",
            i.id
        )
    })
}

/// The example of a recipe whose try run is OVS's own: what the agent gave, with OVS's inputs named.
pub fn example(recipe: &Value, given: &Map<String, Value>) -> Map<String, Value> {
    let mut e = given.clone();
    let names =
        |job: &str| (recipe["capabilities"].as_array()).is_some_and(|c| c.iter().any(|c| c == job));
    let form =
        |id: &str| (recipe["inputs"].as_array()).is_some_and(|i| i.iter().any(|i| i["id"] == id));
    if JOBS.iter().any(|j| names(j)) {
        e.insert(VIDEO.into(), json!("made by OVS"));
        if names(REMOVE_OBJECT) {
            e.insert(MASK.into(), json!("made by OVS"));
        }
        if names(UPSCALE) {
            for (side, n) in SIDES.into_iter().zip([960, 640]) {
                e.insert(side.into(), json!(n));
            }
        }
        if form(FRAMES) {
            e.insert(FRAMES.into(), json!(1));
        }
    }
    e
}

/// The most frames `r` takes at once, when it says so.
pub fn most_frames(r: &Recipe) -> Option<usize> {
    (r.inputs.iter().find(|i| i.id == FRAMES))
        .and_then(|i| i.max)
        .map(|m| m as usize)
}

/// What a model is given.
pub struct Ask<'a> {
    pub job: &'static str,
    pub video: &'a Path,
    /// For `remove-object`.
    pub mask: Option<&'a Path>,
    pub size: (u32, u32),
    /// The size of what comes back: `size`, but for `upscale-video`.
    pub wanted: (u32, u32),
    /// Every frame of `video`.
    pub frames: usize,
}

/// Has `r` do the job: the video it made, of the size wanted and the frames it was given. Its files go to `out`, an empty
/// folder of the caller's.
pub(crate) async fn run(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    ask: &Ask<'_>,
    out: &Path,
    span: (f64, f64),
) -> Result<PathBuf, JobError> {
    let mut given = Map::new();
    if ask.job == UPSCALE {
        given.insert(SIDES[0].into(), json!(ask.wanted.0));
        given.insert(SIDES[1].into(), json!(ask.wanted.1));
    }
    if r.inputs.iter().any(|i| i.id == FRAMES) {
        given.insert(FRAMES.into(), json!(ask.frames));
    }
    let files: Vec<(&str, &Path)> = std::iter::once((VIDEO, ask.video))
        .chain(ask.mask.map(|m| (MASK, m)))
        .collect();
    let wants = Wants {
        job: ask.job,
        size: ask.wanted,
        frames: ask.frames,
    };
    run_job(m, ctx, r, &wants, given, &files, out, span).await
}

/// The video that must come back.
pub(super) struct Wants {
    pub job: &'static str,
    pub size: (u32, u32),
    pub frames: usize,
}

/// Runs `r` on `given` and `files`: the one video it made, as `wants` says it must be. `out` is an empty folder of the
/// caller's.
#[allow(clippy::too_many_arguments)]
pub(super) async fn run_job(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    wants: &Wants,
    mut given: Map<String, Value>,
    files: &[(&str, &Path)],
    out: &Path,
    span: (f64, f64),
) -> Result<PathBuf, JobError> {
    std::fs::create_dir_all(out).map_err(JobError::failed)?;
    given.extend(files.iter().map(|(id, _)| (id.to_string(), json!(id))));
    let mut inputs = check_inputs(r, &given).map_err(JobError::failed)?;
    // As every asset input reaches an adapter.
    for (id, file) in files {
        inputs[*id] = json!({ "asset": "", "path": file.to_string_lossy() });
    }
    let spec = |runs| install::engine_spec_with(m, &install::python_for(m, r), "generate", runs);
    let job = super::generate::engine_job(r, &inputs, out).to_string();
    let result = install::gpu_step(m, ctx, r, spec, Some(job), span)
        .await?
        .ok_or_else(|| JobError::failed(format!("{} finished without a result", r.name)))?;
    let unfit = |what: String| {
        JobError::failed(format!(
            "What {} made does not fit the job {}: {what}.",
            r.name, wants.job
        ))
    };
    let made = one_video(&result, out).map_err(unfit)?;
    unless_cancelled(ctx, async { fits(&made, wants).await.map_err(unfit) }).await?;
    Ok(made)
}

/// The one file `result` names, in `out`.
fn one_video(result: &Value, out: &Path) -> Result<PathBuf, String> {
    let files: Vec<&str> = (result["files"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .collect();
    let [name] = files[..] else {
        return Err(format!("it gave {} files; it must give one", files.len()));
    };
    let p = out.join(name);
    if result["kind"] != "video" || !p.is_file() || !super::inside(out, &p) {
        return Err(format!(
            "it must write a video file into out and return {{\"kind\": \"video\", \"files\": [its name]}}, and gave {name:?}"
        ));
    }
    Ok(p)
}

/// Whether `file` has the size and the frames of what was asked.
async fn fits(file: &Path, wants: &Wants) -> Result<(), String> {
    let read = |e: ovs_media::MediaError| format!("its video does not read ({e})");
    let p = ovs_media::probe(file).await.map_err(read)?;
    let (w, h) = (p.width.unwrap_or(0), p.height.unwrap_or(0));
    if (w, h) != wants.size {
        let what = if wants.job == UPSCALE {
            "the size asked for (width, height)"
        } else {
            "the one it was given"
        };
        return Err(format!(
            "its video is {w} x {h}, and {what} is {} x {}",
            wants.size.0, wants.size.1
        ));
    }
    let n = ovs_media::frame_count(file).await.map_err(read)?;
    if n != wants.frames as u64 {
        let what = if wants.job == super::between::BETWEEN {
            "the pictures asked for are"
        } else {
            "the one it was given has"
        };
        return Err(format!(
            "its video has {n} frames, and {what} {}",
            wants.frames
        ));
    }
    Ok(())
}

/// The pictures of a model's video, in RGB as they are seen.
pub(crate) async fn pictures_of(file: &Path, size: (u32, u32)) -> Result<PicturesIn, JobError> {
    let colours = ovs_media::probe(file).await.map_err(JobError::failed)?;
    let read = colours.colours().read(None).map_err(JobError::failed)?;
    let args = ["-i".into(), file.into(), "-vf".into(), read.into()]
        .into_iter()
        .chain(["-fps_mode", "passthrough"].map(Into::into))
        .collect();
    PicturesIn::open(args, size, Pixels::Rgb).map_err(JobError::failed)
}

/// The try run's picture: a patterned card and a ball go over a wall whose colour runs.
pub(super) const TRY_SIZE: (u32, u32) = (480, 320);
pub(super) const TRY_FRAMES: usize = 30;
/// The frame the second try, of a single one, shows.
pub(super) const TRY_ONE: usize = 12;
pub(super) const CARD: (i32, i32) = (110, 80);
const BALL: i32 = 24;
/// The mask reaches this far over the card.
const GROWN: i32 = 8;

/// The card's left top, and the ball's middle, on a frame.
pub(super) fn places(frame: usize) -> ((i32, i32), (i32, i32)) {
    let k = frame as i32;
    ((60 + 4 * k, 60 + 2 * k), (430 - 4 * k, 275))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum On {
    Card,
    /// Beside the card, still under the mask.
    Edge,
    Ball,
    Wall,
}

fn on(frame: usize, x: i32, y: i32) -> On {
    let ((cx, cy), (bx, by)) = places(frame);
    let within = |more: i32| {
        x >= cx - more && y >= cy - more && x < cx + CARD.0 + more && y < cy + CARD.1 + more
    };
    if within(0) {
        On::Card
    } else if within(GROWN) {
        On::Edge
    } else if (x - bx).pow(2) + (y - by).pow(2) <= BALL * BALL {
        On::Ball
    } else {
        On::Wall
    }
}

/// Far from grey everywhere, so that a hole filled with grey is told from a wall that was painted.
pub(super) fn wall(x: i32, y: i32) -> [u8; 3] {
    let (u, v) = (x as f32 / TRY_SIZE.0 as f32, y as f32 / TRY_SIZE.1 as f32);
    [235.0 - 60.0 * u, 20.0 + 70.0 * v, 15.0 + 35.0 * (u + v)].map(|c| c as u8)
}

fn pixel(frame: usize, x: i32, y: i32) -> [u8; 3] {
    match on(frame, x, y) {
        On::Card => {
            let ((cx, cy), _) = places(frame);
            let light = ((x - cx) / 11 + (y - cy) / 11) % 2 == 0;
            if light { [60, 150, 245] } else { [25, 70, 190] }
        }
        On::Ball => [40, 225, 70],
        On::Edge | On::Wall => wall(x, y),
    }
}

/// Every pixel of a try picture in order.
fn places_of(size: (u32, u32)) -> impl Iterator<Item = (i32, i32)> {
    (0..size.1 as i32).flat_map(move |y| (0..size.0 as i32).map(move |x| (x, y)))
}

/// Writes the try's frames: the video, and the mask when the job has one.
async fn made(frames: &[usize], video: &Path, mask: Option<&Path>) -> Result<(), JobError> {
    let open =
        |file: &Path, as_| PicturesOut::create(file, TRY_SIZE, as_, 24.0).map_err(JobError::failed);
    let mut to = open(video, Pixels::Rgb)?;
    let mut hides = mask.map(|m| open(m, Pixels::Grey)).transpose()?;
    for &k in frames {
        let picture: Vec<u8> = places_of(TRY_SIZE)
            .flat_map(|(x, y)| pixel(k, x, y))
            .collect();
        to.write(&picture).await.map_err(JobError::failed)?;
        if let Some(hides) = &mut hides {
            let under: Vec<u8> = places_of(TRY_SIZE)
                .map(|(x, y)| {
                    if matches!(on(k, x, y), On::Card | On::Edge) {
                        255
                    } else {
                        0
                    }
                })
                .collect();
            hides.write(&under).await.map_err(JobError::failed)?;
        }
    }
    to.finish().await.map_err(JobError::failed)?;
    if let Some(hides) = hides {
        hides.finish().await.map_err(JobError::failed)?;
    }
    Ok(())
}

/// Sums over the try's pictures that tell a job done from one that was not.
#[derive(Default)]
struct Off {
    /// (summed difference, values) under the mask, on the ball, and on the rest of the wall.
    under: (u64, u64),
    ball: (u64, u64),
    wall: (u64, u64),
    /// For a cut-out: (how white, pixels) on the card and off it; and white on, white at all.
    card: (u64, u64),
    beside: (u64, u64),
    both: u64,
    white: u64,
}

fn mean((sum, n): (u64, u64)) -> f64 {
    sum as f64 / n.max(1) as f64
}

fn tenth(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

impl Off {
    /// Counts one picture (RGB) of the answer, for `frame`.
    fn add(&mut self, frame: usize, given: &[u8]) {
        for ((x, y), got) in places_of(TRY_SIZE).zip(given.as_chunks::<3>().0) {
            let at = on(frame, x, y);
            let right = match at {
                On::Card | On::Edge => wall(x, y),
                _ => pixel(frame, x, y),
            };
            let far: u64 = (got.iter().zip(right))
                .map(|(a, b)| u64::from(a.abs_diff(b)))
                .sum();
            let sum = match at {
                On::Card | On::Edge => &mut self.under,
                On::Ball => &mut self.ball,
                On::Wall => &mut self.wall,
            };
            *sum = (sum.0 + far, sum.1 + 3);
            let sum = if at == On::Card {
                &mut self.card
            } else {
                &mut self.beside
            };
            *sum = (sum.0 + u64::from(got[1]), sum.1 + 1);
            if got[1] >= 128 {
                self.white += 1;
                self.both += u64::from(at == On::Card);
            }
        }
    }

    fn removed(&self) -> Result<Value, String> {
        let (under, ball, rest) = (mean(self.under), mean(self.ball), mean(self.wall));
        if rest > 16.0 || ball > 60.0 {
            return Err(format!(
                "in OVS's moving test picture what is not under the mask came back {:.0} of 255 off, and a ball that goes over \
                 it {ball:.0} off: check that the colours (RGB), the size the model works at and the order of frames are \
                 carried back right",
                rest
            ));
        }
        if under > 30.0 {
            return Err(format!(
                "in OVS's moving test picture what lies under the mask is {under:.0} of 255 from the wall that is truly there: \
                 white in the mask is what goes, and its place must be painted as if it had never been there"
            ));
        }
        Ok(json!({ "offUnder": tenth(under), "offElsewhere": tenth(rest) }))
    }

    fn cut_out(&self) -> Result<Value, String> {
        let (card, beside) = (mean(self.card), mean(self.beside));
        if card < 64.0 && beside > 190.0 {
            return Err(
                "its picture is the wrong way round: white is the subject that stays, black is what goes".into(),
            );
        }
        let all = self.card.1 + self.beside.1;
        let either = self.card.1 + self.white - self.both;
        let part = |a: u64, b: u64| tenth(100.0 * a as f64 / b.max(1) as f64);
        let mut v = json!({ "coversPercent": part(self.white, all), "agreesPercent": part(self.both, either) });
        if self.both * 2 < self.card.1 {
            v["note"] = json!(
                "It did not take the card in OVS's test picture for the subject. A model for people is right not to; look at a \
                 real clip before you trust it."
            );
        }
        Ok(v)
    }
}

/// The try run of a new model for `job`: OVS's own picture, moving and then a single frame of it. The value describes it for
/// the agent, as `agent::judge`'s does.
pub(crate) async fn try_out(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    job: &'static str,
    dir: &Path,
) -> Result<Value, JobError> {
    if job == UPSCALE {
        return super::upscale_try::try_out(m, ctx, r, dir).await;
    }
    let most = most_frames(r).unwrap_or(TRY_FRAMES).min(TRY_FRAMES);
    let mut told = json!(null);
    for (i, frames) in [(0..most).collect(), vec![TRY_ONE]].iter().enumerate() {
        let work = dir.join(format!("{job}-{}", i + 1));
        std::fs::create_dir_all(&work).map_err(JobError::failed)?;
        let (video, hides) = (work.join("video.mkv"), work.join("mask.mkv"));
        let mask = (job == REMOVE_OBJECT).then_some(hides.as_path());
        unless_cancelled(ctx, made(frames, &video, mask)).await?;
        let ask = Ask {
            job,
            video: &video,
            mask,
            size: TRY_SIZE,
            wanted: TRY_SIZE,
            frames: frames.len(),
        };
        let at = 0.98 + 0.01 * i as f64;
        let file = run(m, ctx, r, &ask, &work.join("out"), (at, at + 0.01)).await?;
        let off = unless_cancelled(ctx, compare(&file, frames)).await?;
        let judged = if job == REMOVE_OBJECT {
            off.removed()
        } else {
            off.cut_out()
        };
        let mut now = judged.map_err(JobError::failed)?;
        if i == 0 {
            now["kind"] = json!("video");
            now["frames"] = json!(frames.len());
            now["files"] = json!([{ "file": file.to_string_lossy() }]);
            told = now;
        }
    }
    Ok(told)
}

async fn compare(file: &Path, frames: &[usize]) -> Result<Off, JobError> {
    let mut from = pictures_of(file, TRY_SIZE).await?;
    let mut off = Off::default();
    for &k in frames {
        let Some(p) = from.next().await.map_err(JobError::failed)? else {
            break;
        };
        off.add(k, &p);
    }
    Ok(off)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn off(of: impl Fn(usize, i32, i32) -> [u8; 3]) -> Off {
        let mut o = Off::default();
        for k in [0, 15, 29] {
            let p: Vec<u8> = places_of(TRY_SIZE).flat_map(|(x, y)| of(k, x, y)).collect();
            o.add(k, &p);
        }
        o
    }

    fn cleaned(k: usize, x: i32, y: i32) -> [u8; 3] {
        match on(k, x, y) {
            On::Card | On::Edge => wall(x, y),
            _ => pixel(k, x, y),
        }
    }

    #[test]
    fn the_try_tells_a_painted_wall_from_every_way_to_get_it_wrong() {
        let v = off(cleaned).removed().unwrap();
        assert_eq!(
            (v["offUnder"].as_f64(), v["offElsewhere"].as_f64()),
            (Some(0.0), Some(0.0))
        );
        // One that is a little off, as every model is, passes.
        off(|k, x, y| cleaned(k, x, y).map(|c| c.saturating_add(12)))
            .removed()
            .unwrap();

        let under = |k, x, y| matches!(on(k, x, y), On::Card | On::Edge);
        let grey = |k: usize, x: i32, y: i32| {
            if under(k, x, y) {
                [128; 3]
            } else {
                pixel(k, x, y)
            }
        };
        assert!(off(grey).removed().unwrap_err().contains("under the mask"));
        let all_grey = |_: usize, _: i32, _: i32| [128; 3];
        assert!(off(all_grey).removed().is_err());
        assert!(off(pixel).removed().is_err(), "the card is still there");
        assert!(off(|_, _, _| [0; 3]).removed().is_err(), "black");
        let swapped = |k: usize, x: i32, y: i32| {
            let [r, g, b] = cleaned(k, x, y);
            [b, g, r]
        };
        assert!(off(swapped).removed().unwrap_err().contains("colours"));
        let backwards = |k: usize, x: i32, y: i32| cleaned(TRY_FRAMES - 1 - k, x, y);
        assert!(
            off(backwards)
                .removed()
                .unwrap_err()
                .contains("order of frames")
        );
        let mirrored = |k: usize, x: i32, y: i32| cleaned(k, TRY_SIZE.0 as i32 - 1 - x, y);
        assert!(off(mirrored).removed().is_err());
    }

    #[test]
    fn a_cut_out_is_told_the_right_way_round() {
        let card = |k: usize, x: i32, y: i32| {
            if on(k, x, y) == On::Card {
                [255; 3]
            } else {
                [0; 3]
            }
        };
        let v = off(card).cut_out().unwrap();
        assert!(
            v["agreesPercent"].as_f64().unwrap() > 99.0 && v["note"].is_null(),
            "{v}"
        );
        let inverted = |k: usize, x: i32, y: i32| card(k, x, y).map(|c| 255 - c);
        assert!(
            off(inverted)
                .cut_out()
                .unwrap_err()
                .contains("wrong way round")
        );
        // Nobody found: told, not refused.
        let v = off(|_, _, _| [0; 3]).cut_out().unwrap();
        assert!(v["note"].is_string() && v["coversPercent"] == 0.0, "{v}");
    }

    #[test]
    fn the_ball_never_meets_the_mask() {
        for k in 0..TRY_FRAMES {
            let ((_, cy), (_, by)) = places(k);
            assert!(cy + CARD.1 + GROWN < by - BALL);
        }
    }
}
