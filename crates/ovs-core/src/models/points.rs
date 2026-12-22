//! `track-points`: the job Follow object asks a model for (`crate::track::object`). OVS brings no tracker: any model the
//! person's agent makes with `write_model` does it, as long as it keeps this contract, which OVS checks when the recipe
//! comes in, at its try run and at every run after. The words an agent reads are in `playbooks/guide/models.md`,
//! "A model for one of OVS's tools": keep the two alike.
//!
//! In: `video` (exactly the frames to follow through, without sound), `points` (JSON `[[x, y], …]` in the video's pixels,
//! from its left top) as they lie on frame `atFrame` (from 0). Out: one JSON file, `{"points": [[[x, y, seen], …], …]}`:
//! for every frame of the video every point, in the order given.
use std::path::Path;

use axum::http::StatusCode;
use ovs_media::track::Seen;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::recipe::{Input, Recipe, check_inputs};
use super::{Models, install};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{JobCtx, JobError};

pub const TRACK_POINTS: &str = "track-points";
/// What such a recipe makes (its `kind` and `output`).
pub const OUTPUT: &str = "points";
const VIDEO: &str = "video";
const POINTS: &str = "points";
const AT: &str = "atFrame";
/// The largest answer that is read.
const MOST_BYTES: u64 = 256 * 1024 * 1024;

/// Whether `r` says it does this job.
pub fn does(r: &Recipe) -> bool {
    r.capabilities.iter().any(|c| c == TRACK_POINTS)
}

/// Checks the form of a recipe that names the job.
pub fn check(r: &Recipe) -> Result<(), String> {
    let must = |what: &str| {
        Err(format!(
            "a {TRACK_POINTS} recipe {what} (get_guide(\"models\"), \"A model for one of OVS's tools\")"
        ))
    };
    if !does(r) {
        return if r.output == OUTPUT {
            must("names the capability \"track-points\"")
        } else {
            Ok(())
        };
    }
    if r.output != OUTPUT || r.kind != OUTPUT {
        return must("has kind and output \"points\"");
    }
    let has = |id: &str, kind: &str| r.inputs.iter().any(|i| i.id == id && i.kind == kind);
    if !has(VIDEO, "asset") || !has(POINTS, "text") || !has(AT, "integer") {
        return must(
            "has the inputs {id: \"video\", type: \"asset\"}, {id: \"points\", type: \"text\"} and {id: \"atFrame\", type: \"integer\"}",
        );
    }
    let ours = |i: &&Input| {
        i.required && i.default.is_none() && ![VIDEO, POINTS, AT].contains(&i.id.as_str())
    };
    if let Some(i) = r.inputs.iter().find(ours) {
        return must(&format!(
            "needs no other input that has no default, as OVS runs it by itself: {:?}",
            i.id
        ));
    }
    Ok(())
}

/// The example of a recipe whose try run is OVS's own: what the agent gave, with OVS's inputs named.
pub fn example(recipe: &Value, given: &Map<String, Value>) -> Map<String, Value> {
    let mut e = given.clone();
    // One that only makes points is told that the capability is missing, not that its example is.
    let ours = recipe["output"] == OUTPUT
        || (recipe["capabilities"].as_array()).is_some_and(|c| c.iter().any(|c| c == TRACK_POINTS));
    if ours {
        e.insert(VIDEO.into(), json!("made by OVS"));
        e.insert(POINTS.into(), json!("[[0, 0]]"));
        e.insert(AT.into(), json!(0));
    }
    e
}

/// The installed model that does the job: of several the one installed last. Without one, 409 `NeedsModel`.
pub fn pick(m: &Models) -> ApiResult<Recipe> {
    (m.recipes().into_iter())
        .filter(|r| does(r) && r.family.is_none() && check(r).is_ok() && m.installed(&r.id))
        .max_by_key(|r| {
            std::fs::metadata(m.paths.marker(&r.id))
                .and_then(|f| f.modified())
                .ok()
        })
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "NeedsModel",
                format!(
                    "No installed model can do this job ({TRACK_POINTS}). OVS brings none: find one that fits this PC and the \
                     user's work, write it with write_model and let the user allow it. What it gets and must give back: \
                     get_guide(\"models\"), \"A model for one of OVS's tools\"."
                ),
            )
        })
}

/// What a tracker is asked.
pub struct Ask<'a> {
    pub video: &'a Path,
    pub size: (u32, u32),
    /// Every frame of `video`.
    pub frames: usize,
    /// The frame the points lie on.
    pub at: usize,
    /// In the video's pixels.
    pub points: &'a [(f64, f64)],
}

/// Has `r` follow the points: every point on every frame (as shares of the picture), fitting the contract. Its files go
/// to `out`, an empty folder of the caller's.
pub(crate) async fn track(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    ask: &Ask<'_>,
    out: &Path,
    span: (f64, f64),
) -> Result<Vec<Vec<Seen>>, JobError> {
    std::fs::create_dir_all(out).map_err(JobError::failed)?;
    let round = |v: f64| (v * 100.0).round() / 100.0;
    let points: Vec<_> = (ask.points.iter())
        .map(|p| [round(p.0), round(p.1)])
        .collect();
    let given = Map::from_iter([
        (VIDEO.into(), json!("frames")),
        (POINTS.into(), json!(json!(points).to_string())),
        (AT.into(), json!(ask.at)),
    ]);
    let mut inputs = check_inputs(r, &given).map_err(JobError::failed)?;
    // As every asset input reaches an adapter.
    inputs[VIDEO] = json!({ "asset": "", "path": ask.video.to_string_lossy() });
    let spec = install::engine_spec_with(m, &install::python_for(m, r), "generate");
    let job = super::generate::engine_job(r, &inputs, out).to_string();
    let result = install::gpu_step(m, ctx, spec, Some(job), span)
        .await?
        .ok_or_else(|| JobError::failed(format!("{} finished without a result", r.name)))?;
    read(&result, out, ask).map_err(|what| {
        JobError::failed(format!(
            "What {} gave back does not fit the job {TRACK_POINTS}: {what}.",
            r.name
        ))
    })
}

/// Where a point is (no number when it is not seen), and whether it is seen.
type Told = (Option<f64>, Option<f64>, Flag);

#[derive(Deserialize)]
struct Given {
    points: Vec<Vec<Told>>,
}

/// Seen or not, as Python writes it: a truth value, or a number from 0 to 1.
#[derive(Deserialize)]
#[serde(untagged)]
enum Flag {
    Is(bool),
    How(f64),
}

/// Reads the one file `result` names and checks it against what was asked.
fn read(result: &Value, out: &Path, ask: &Ask) -> Result<Vec<Vec<Seen>>, String> {
    let files: Vec<&str> = (result["files"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .collect();
    let [name] = files[..] else {
        return Err(format!("it gave {} files; it must give one", files.len()));
    };
    let p = out.join(name);
    if result["kind"] != OUTPUT || !p.is_file() || !super::inside(out, &p) {
        return Err(format!(
            "it must write a JSON file into out and return {{\"kind\": \"points\", \"files\": [its name]}}, and gave {name:?}"
        ));
    }
    let len = std::fs::metadata(&p).map_or(0, |m| m.len());
    if len > MOST_BYTES {
        return Err(format!("{name} is {} MB", len / 1024 / 1024));
    }
    let text = std::fs::read(&p).map_err(|e| format!("{name}: {e}"))?;
    let given: Given = serde_json::from_slice(&text)
        .map_err(|e| format!("{name} is not {{\"points\": [[[x, y, seen], …], …]}} ({e})"))?;
    if given.points.len() != ask.frames {
        return Err(format!(
            "it has {} frames, and the video has {}",
            given.points.len(),
            ask.frames
        ));
    }
    let n = ask.points.len();
    if let Some((k, f)) = (given.points.iter().enumerate()).find(|(_, f)| f.len() != n) {
        return Err(format!("frame {k} has {} points of {n}", f.len()));
    }
    let (w, h) = (f64::from(ask.size.0), f64::from(ask.size.1));
    let frames: Vec<Vec<Seen>> = (given.points.iter())
        .map(|f| f.iter().map(|p| seen(p, (w, h))).collect())
        .collect();
    // On the frame they were given on they lie where they were given: a mix-up of x and y, of sizes or of frames shows.
    let mut off: Vec<f64> = (frames[ask.at].iter().zip(ask.points))
        .filter(|(s, _)| s.seen)
        .map(|(s, p)| (s.x * w - p.0).hypot(s.y * h - p.1))
        .collect();
    if off.is_empty() {
        return Err(format!(
            "no point is seen on frame {}, the one they were given on",
            ask.at
        ));
    }
    let off = middle(&mut off);
    if off > (w.max(h) / 100.0).max(3.0) {
        return Err(format!(
            "on frame {}, the one they were given on, the points lie {off:.0} px from where they were given (x to the right, \
             y down, in the video's pixels)",
            ask.at
        ));
    }
    Ok(frames)
}

fn seen((x, y, flag): &Told, (w, h): (f64, f64)) -> Seen {
    let is = match flag {
        Flag::Is(b) => *b,
        Flag::How(v) => *v >= 0.5,
    };
    match (x, y) {
        (Some(x), Some(y)) if is => Seen {
            x: x / w,
            y: y / h,
            seen: true,
        },
        _ => Seen {
            x: 0.0,
            y: 0.0,
            seen: false,
        },
    }
}

fn middle(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::MAX)
}

/// The try run's picture: a patterned card going over a patterned wall.
const TRY_SIZE: (usize, usize) = (320, 240);
const TRY_FRAMES: usize = 32;
const TRY_AT: usize = 12;
const CARD: (usize, usize) = (110, 80);

/// The card's left top on a frame.
fn card(frame: usize) -> (usize, usize) {
    (40 + 3 * frame, 50 + 2 * frame)
}

/// Smooth random patches of some twelve pixels, 0..1.
fn pattern(seed: u64, (w, h): (usize, usize)) -> Vec<f32> {
    let mut rng = fastrand::Rng::with_seed(seed);
    let cell = 12;
    let across = w / cell + 2;
    let knots: Vec<f32> = (0..across * (h / cell + 2)).map(|_| rng.f32()).collect();
    let mut out = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let (i, j) = (x / cell, y / cell);
            let (u, v) = ((x % cell) as f32 / 12.0, (y % cell) as f32 / 12.0);
            let k = |i: usize, j: usize| knots[j * across + i];
            let top = k(i, j) * (1.0 - u) + k(i + 1, j) * u;
            let low = k(i, j + 1) * (1.0 - u) + k(i + 1, j + 1) * u;
            out.push(top * (1.0 - v) + low * v);
        }
    }
    out
}

fn made_frames() -> Vec<u8> {
    let (w, h) = TRY_SIZE;
    let (wall, face) = (pattern(3, TRY_SIZE), pattern(8, CARD));
    let mut out = Vec::with_capacity(w * h * 3 * TRY_FRAMES);
    for f in 0..TRY_FRAMES {
        let (cx, cy) = card(f);
        for y in 0..h {
            for x in 0..w {
                let on = x >= cx && y >= cy && x < cx + CARD.0 && y < cy + CARD.1;
                let (v, tint) = if on {
                    (face[(y - cy) * CARD.0 + x - cx], [255.0, 170.0, 90.0])
                } else {
                    (wall[y * w + x], [90.0, 130.0, 170.0])
                };
                out.extend(tint.map(|t| (t * (0.15 + 0.85 * v)) as u8));
            }
        }
    }
    out
}

/// The try run of a new tracker: OVS's own moving picture, whose way is known. The value describes it for the agent, as
/// `agent::judge`'s does.
pub(crate) async fn try_out(
    m: &Models,
    ctx: &JobCtx,
    r: &Recipe,
    dir: &Path,
) -> Result<Value, JobError> {
    let raw = dir.join("frames.rgb");
    let to = raw.clone();
    // Not flushed: a work file, thrown away with the try.
    tokio::task::spawn_blocking(move || std::fs::write(to, made_frames()))
        .await
        .map_err(JobError::failed)?
        .map_err(JobError::failed)?;
    let video = dir.join("video.mkv");
    let size = format!("{}x{}", TRY_SIZE.0, TRY_SIZE.1);
    let mut args: Vec<std::ffi::OsString> = [
        "-f", "rawvideo", "-pix_fmt", "rgb24", "-r", "24", "-s", &size, "-i",
    ]
    .map(Into::into)
    .into();
    args.push(raw.clone().into());
    args.extend(["-c:v", "ffv1", "-pix_fmt", "yuv420p"].map(Into::into));
    crate::vfx::unless_cancelled(ctx, crate::vfx::ffmpeg(&args, &video)).await?;
    let _ = std::fs::remove_file(&raw);
    let (cx, cy) = card(TRY_AT);
    let points: Vec<(f64, f64)> = (0..9)
        .map(|i| {
            let (u, v) = (0.2 + 0.3 * (i % 3) as f64, 0.2 + 0.3 * (i / 3) as f64);
            (cx as f64 + u * CARD.0 as f64, cy as f64 + v * CARD.1 as f64)
        })
        .collect();
    let ask = Ask {
        video: &video,
        size: (TRY_SIZE.0 as u32, TRY_SIZE.1 as u32),
        frames: TRY_FRAMES,
        at: TRY_AT,
        points: &points,
    };
    let given = track(m, ctx, r, &ask, &dir.join("out"), (0.99, 1.0)).await?;
    let off = judge(&given, &points)?;
    Ok(
        json!({ "kind": OUTPUT, "frames": TRY_FRAMES, "points": points.len(), "offPx": (off * 10.0).round() / 10.0 }),
    )
}

/// How far from the card's way the points are on the middle one of all places; an error when it is no following.
fn judge(given: &[Vec<Seen>], points: &[(f64, f64)]) -> Result<f64, JobError> {
    let from = card(TRY_AT);
    let mut off = vec![];
    for (k, f) in given.iter().enumerate() {
        let now = card(k);
        let moved = (now.0 as f64 - from.0 as f64, now.1 as f64 - from.1 as f64);
        for (s, p) in f.iter().zip(points).filter(|(s, _)| s.seen) {
            let (x, y) = (s.x * TRY_SIZE.0 as f64, s.y * TRY_SIZE.1 as f64);
            off.push((x - p.0 - moved.0).hypot(y - p.1 - moved.1));
        }
    }
    let all = given.len() * points.len();
    if off.len() * 2 < all {
        return Err(JobError::failed(format!(
            "in OVS's moving test picture it saw the points in {} of {all} places, where all of them can be seen",
            off.len()
        )));
    }
    let off = middle(&mut off);
    if off > 4.0 {
        return Err(JobError::failed(format!(
            "in OVS's moving test picture the points it gave back lie {off:.0} px from where they went: check that x and y, \
             the size the model works at and the order of frames are carried back right, both before and after atFrame"
        )));
    }
    Ok(off)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(ask: &Ask, text: &str) -> Result<Vec<Vec<Seen>>, String> {
        let d = std::env::temp_dir().join(format!("ovs-points-{}", crate::jobs::random_uuid()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("points.json"), text).unwrap();
        let r = read(
            &json!({ "kind": "points", "files": ["points.json"] }),
            &d,
            ask,
        );
        std::fs::remove_dir_all(&d).unwrap();
        r
    }

    #[test]
    fn what_comes_back_is_checked() {
        let points = [(50.0, 20.0), (80.0, 40.0)];
        let ask = Ask {
            video: Path::new("v.mkv"),
            size: (200, 100),
            frames: 2,
            at: 1,
            points: &points,
        };
        let ok = answer(&ask, r#"{"points": [[[40, 20, true], [null, null, false]], [[50.4, 20, 0.9], [80, 40, 1]]]}"#).unwrap();
        assert_eq!(
            ok[0][0],
            Seen {
                x: 0.2,
                y: 0.2,
                seen: true
            }
        );
        assert!(!ok[0][1].seen && ok[1][0].seen && ok[1][1].seen);
        for (text, says) in [
            (
                r#"{"points": [[[50, 20, true], [80, 40, true]]]}"#,
                "1 frames, and the video has 2",
            ),
            (
                r#"{"points": [[[50, 20, true]], [[50, 20, true], [80, 40, true]]]}"#,
                "1 points of 2",
            ),
            (
                r#"{"points": [[[50, 20, true], [80, 40, true]], [[20, 50, true], [40, 80, true]]]}"#,
                "px from where",
            ),
            (
                r#"{"points": [[[50, 20, true], [80, 40, true]], [[50, 20, false], [80, 40, 0]]]}"#,
                "no point is seen",
            ),
            (r#"[1, 2]"#, "is not"),
        ] {
            let e = answer(&ask, text).unwrap_err();
            assert!(e.contains(says), "{e}");
        }
    }

    #[test]
    fn the_try_tells_following_from_standing_still() {
        let points = [(80.0, 90.0), (100.0, 100.0)];
        let at = |k: usize, go: f64| -> Vec<Seen> {
            let d = k as f64 - TRY_AT as f64;
            (points.iter())
                .map(|p| Seen {
                    x: (p.0 + 3.0 * d * go) / 320.0,
                    y: (p.1 + 2.0 * d * go) / 240.0,
                    seen: true,
                })
                .collect()
        };
        let way = |go: f64| (0..TRY_FRAMES).map(|k| at(k, go)).collect::<Vec<_>>();
        assert!(judge(&way(1.0), &points).unwrap() < 0.01);
        assert!(judge(&way(0.0), &points).is_err());
        assert!(judge(&way(-1.0), &points).is_err());
        assert_eq!(made_frames().len(), 320 * 240 * 3 * TRY_FRAMES);
    }
}
