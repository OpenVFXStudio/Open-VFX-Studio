//! Reframe (spec: Open-VFX-Studio-dev specs/2026-12-23-reframe-design): a clip that reaches over the frame is moved so
//! that the person in it stays in the frame. What was seen ([`super::seen`]) becomes the calmest way of the frame
//! ([`super::camera`]) and ordinary keys on the clip, each shot of its file by itself: where the picture cuts, the frame
//! cuts.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ovs_media::track::Progress;
use ovs_project::{
    Actor, AssetKind, ClipItem, Ease, Item, Key, Keyed, State, TrackKind, clip_key_frame,
};
use ovs_render::RenderError;
use ovs_render::effects::steady_moves;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::camera::{self, Shot, Speeds};
use super::follow::{At, Method, refused};
use super::pin::{Samples, fewest};
use super::seen::{self, Seen, Who};
use super::steady::Steadying;
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobCtx, JobError, JobSpec};
use crate::landing::{Edit, Landing, What, or_wait, still_there};
use crate::models::Models;
use crate::service::ProjectService;
use crate::vfx::geometry::{Place, edges, to_output};
use crate::vfx::{Found, MadeFor, find_clip};

/// What stays in the frame.
#[derive(Debug, Clone)]
pub enum Keep {
    /// The one these words name, found in every shot by itself.
    Find(String),
    /// What was pointed at, through the shot it was pointed at in. `picture`: in shares of the file's own picture, not
    /// of the frame (what is outside the frame can be pointed at then).
    At {
        at: At,
        picture: bool,
        method: Method,
    },
    /// All of the picture, with bars beside it, or itself blurred there.
    Whole { blur: bool },
}

pub struct Ask {
    /// The clips; none: every clip of the timeline that reaches over the frame.
    pub items: Option<Vec<String>>,
    pub sequence: Option<String>,
    pub keep: Keep,
    /// The shot it is for, in timeline seconds (with [`Keep::At`], and [`Keep::Whole`] for one shot alone).
    pub at_sec: Option<f64>,
    pub actor: Actor,
    pub run_id: Option<String>,
}

/// The person may be this share of the frame away from its middle before it moves: they stay in the middle quarter.
const ZONE: f64 = 1.0 / 8.0;
/// Out of it and back within this many seconds, they are not followed as long as they are this share of the frame from
/// its middle at the most: the first, up to the second for someone who goes out too fast.
const BRIEF: f64 = 1.0;
const KEEP: (f64, f64) = (0.3, 0.425);
/// Its speeds in frame widths a second.
const SPEED: Speeds = Speeds {
    slow: 0.35,
    easy: 0.75,
    fast: 1.25,
};
/// Seconds a change of its speed is spread over.
const SOFT: f64 = 2.0 / 3.0;
/// Who is taller than this share of the frame has their head kept, this far from its top.
const TALL: f64 = 0.75;
const HEAD: f64 = 0.12;
/// Keys may be this far off the way (project pixels; shares of a size).
const NEAR: f64 = 0.5;
const NEAR_SIZE: f64 = 0.001;
/// Two people whose middles are farther apart than this share of the frame do not fit into it.
const FAR: f64 = 0.8;
/// A frame that was looked at counts for one the clip shows this many of the file's frames away.
const NEXT: i64 = 8;
/// Unseen for longer than this (seconds) is said.
const UNSEEN: f64 = 1.0;
/// The background behind a whole picture is this much larger than it has to be: its blurred edge is outside.
const BEHIND: f64 = 1.08;
/// And that blur this much larger than the frame, on each side, in project pixels.
const OVER: f64 = 8.0;

fn conflict(code: &str, message: &str) -> ApiError {
    ApiError::new(axum::http::StatusCode::CONFLICT, code, message)
}

/// How a clip lies on its frame at a timeline frame, `larger` times as large and without its own x and y (what a preset
/// adds to them stays in it).
fn unmoved(f: &Found, frame: i64, larger: f64) -> Place {
    let mut p = f.place_at(Some(frame as f64 / f.fps));
    let k = clip_key_frame(&f.clip, frame - f.clip.start) as f64;
    p.v.x -= f.clip.transform.x.at(k);
    p.v.y -= f.clip.transform.y.at(k);
    p.v.scale *= larger;
    p
}

/// The edges of its picture then, from the frame's middle in project pixels: left, top, right, bottom.
fn lies(f: &Found, p: &Place) -> [f64; 4] {
    let (w, h) = f.out_size;
    let [l, t, r, b] = edges(p, f.out_size, f.src_size);
    [(l - 0.5) * w, (t - 0.5) * h, (r - 0.5) * w, (b - 0.5) * h]
}

fn times(f: &Found) -> std::ops::Range<i64> {
    f.clip.start..f.clip.start + f.clip.len()
}

fn turns(c: &ClipItem) -> bool {
    match &c.transform.rotation {
        Keyed::Num(v) => *v != 0.0,
        Keyed::Keys { keys } => keys.iter().any(|k| k.v != 0.0),
    }
}

/// Whether some of its picture lies outside the frame while the rest fills it.
fn reaches_over(f: &Found) -> bool {
    let (w, h) = f.out_size;
    times(f).step_by((f.fps as usize).max(1)).any(|t| {
        let [l, u, r, b] = lies(f, &unmoved(f, t, 1.0));
        let (over_x, over_y) = (r - l - w, b - u - h);
        // A pixel or two is how a file's own shape differs from the frame's.
        over_x.max(over_y) > 0.02 * w.max(h) && over_x.min(over_y) > -2.0
    })
}

/// The clips asked for, or all that need it.
fn clips(svc: &ProjectService, ask: &Ask) -> ApiResult<Vec<Found>> {
    let (_, state) = svc.require()?;
    if let Some(ids) = &ask.items {
        if ids.is_empty() {
            return Err(ApiError::invalid("items: name at least one clip"));
        }
        let mut out = vec![];
        for id in ids {
            let f = find_clip(svc, id, ask.sequence.as_deref())?;
            if turns(&f.clip) {
                return Err(conflict(
                    "Turned",
                    "This clip is turned. Reframe works on clips that stand upright: set its rotation to 0 first.",
                ));
            }
            out.push(f);
        }
        return Ok(out);
    }
    let sid = (ask.sequence.clone()).map_or_else(|| svc.open_sequence(), Ok)?;
    let seq = (state.sequences.get(&sid))
        .ok_or_else(|| ApiError::not_found(format!("sequence {sid} not found")))?;
    let out: Vec<Found> = (seq.tracks.iter())
        .filter(|t| t.kind == TrackKind::Video && !t.locked && !t.muted)
        .flat_map(|t| &t.items)
        .filter(|i| matches!(i, Item::Clip(c) if !turns(c)))
        .filter_map(|i| find_clip(svc, i.id(), Some(&sid)).ok())
        .filter(reaches_over)
        .collect();
    if out.is_empty() {
        return Err(conflict(
            "NothingOver",
            "No clip reaches over the frame, so there is nothing to move.",
        ));
    }
    Ok(out)
}

/// The source frames a clip shows, `[from, to)`.
fn shown(f: &Found) -> (i64, i64) {
    if f.src_kind == AssetKind::Image {
        return (0, 1);
    }
    let ends = [0, f.clip.len() - 1].map(|t| f.clip.shown_frame_at(t));
    (ends[0].min(ends[1]), ends[0].max(ends[1]) + 1)
}

pub(super) fn source_at(f: &Found, frame: i64) -> i64 {
    if f.src_kind == AssetKind::Image {
        return 0;
    }
    f.clip.shown_frame_at(frame - f.clip.start)
}

/// Starts it. The job ends with the edit made: `{shots: [{item, fromSec, toSec, did, keys, apart?, unseen?}], keys}`.
pub fn start(m: Arc<Models>, svc: Arc<ProjectService>, ask: Ask) -> ApiResult<Job> {
    let (dir, _) = svc.require()?;
    let clips = clips(&svc, &ask)?;
    let at = ask.at_sec.map(|s| (s * clips[0].fps).round() as i64);
    if matches!(ask.keep, Keep::At { .. }) && clips.len() > 1 {
        return Err(ApiError::invalid("point or box is for one clip: name it"));
    }
    if let Some(at) = at
        && !(clips.len() == 1 && times(&clips[0]).contains(&at))
    {
        return Err(conflict(
            "NotThere",
            "The clip is not shown at that time. Name one clip, and a time at which it is shown.",
        ));
    }
    // What is missing, and what is not on the picture, is said before anything starts.
    let who = match &ask.keep {
        Keep::Whole { .. } => None,
        keep => Some(Who::of(&m, keep, &clips[0], at)?),
    };
    let subject = match &clips[..] {
        [one] => (one.src_path.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        many => format!("{} clips", many.len()),
    };
    let size = clips.iter().map(|f| f.clip.len()).sum::<i64>() as f64;
    let gpu = who.as_ref().is_some_and(Who::has_models);
    let jobs = svc.clone();
    let work = Work {
        ask,
        dir,
        clips,
        at,
        who,
    };
    let spec = JobSpec::new(
        super::REFRAME_KIND,
        format!("Reframe: {subject}"),
        gpu,
        move |ctx| async move { run(m, svc, work, ctx).await },
    );
    Ok(jobs.jobs().add(spec.with_size(size).about(subject)))
}

struct Work {
    ask: Ask,
    dir: PathBuf,
    clips: Vec<Found>,
    at: Option<i64>,
    who: Option<Who>,
}

/// One clip's shots and what was seen in them, in the file's own frames and pixels: the clip may be moved, cut or scaled
/// before it lands.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Watched {
    pub clip: MadeFor,
    pub shots: Vec<SourceShot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SourceShot {
    /// The file's frames `[from, to)`.
    pub from: i64,
    pub to: i64,
    /// Not asked about: it stays as it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub other: bool,
    /// In order; empty: nobody was found.
    pub seen: Vec<Seen>,
    /// Where another one stood on the frames looked at: the frame, and the file's pixels across and down.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<(i64, f64, f64)>,
}

/// What the edit is, for the job itself and for one that lands later.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Reframed {
    pub clips: Vec<Watched>,
    /// The whole picture is shown; `Some(true)`: with itself blurred behind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub whole: Option<bool>,
}

/// Where the file of `f` cuts, as shots; `at`: only the one with this source frame is asked about.
async fn shots(
    f: &Found,
    at: Option<i64>,
    look: bool,
    ctx: &JobCtx,
    progress: Progress,
) -> Result<Vec<SourceShot>, JobError> {
    let over = shown(f);
    let cancel = ctx.cancel_token();
    let still = f.src_kind == AssetKind::Image;
    if f.clip.steady.is_some() && !still {
        // Known already as a rule: it was measured when it was steadied.
        match steady_moves(&f.dir, &f.src_path, over, f.fps, &cancel, None).await {
            Ok(_) => {}
            Err(RenderError::Cancelled) => return Err(JobError::Cancelled),
            Err(e) => return Err(JobError::failed(e)),
        }
    }
    let mut starts = vec![over.0];
    if look && !still {
        let cuts = ovs_media::track::cuts_in(&f.src_path, over, f.fps, &cancel, Some(progress));
        starts.extend(cuts.await?);
    }
    let ends: Vec<i64> = starts.iter().skip(1).copied().chain([over.1]).collect();
    Ok((starts.into_iter().zip(ends))
        .map(|(from, to)| SourceShot {
            from,
            to,
            other: at.is_some_and(|at| !(from..to).contains(&at)),
            seen: vec![],
            others: vec![],
        })
        .collect())
}

async fn run(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    w: Work,
    ctx: JobCtx,
) -> Result<Value, JobError> {
    still_there(&w.dir)?;
    // A picture shown whole all through needs no cuts.
    let look = w.at.is_some() || w.who.is_some();
    let many = w.clips.len() as f64;
    let mut clips = vec![];
    for (n, f) in w.clips.iter().enumerate() {
        let c = ctx.clone();
        let progress: Progress = Arc::new(move |v| c.progress(0.1 * (n as f64 + v) / many));
        clips.push(Watched {
            clip: f.made_for(),
            shots: shots(f, w.at.map(|t| source_at(f, t)), look, &ctx, progress).await?,
        });
    }
    if let Some(who) = &w.who {
        seen::watch(&m, &ctx, who, &w.clips, &mut clips, (0.1, 0.98)).await?;
        if (clips.iter().flat_map(|c| &c.shots)).all(|s| s.seen.is_empty()) {
            return Err(refused(
                "NobodyFound",
                "Nobody was found there. Point at them on a frame where they are seen well.",
            ));
        }
    }
    let made = Reframed {
        clips,
        whole: match w.ask.keep {
            Keep::Whole { blur } => Some(blur),
            _ => None,
        },
    };
    let (actor, run_id) = (w.ask.actor, w.ask.run_id);
    // The run it was asked in may be over by now.
    let run = svc.open_run(run_id.as_deref());
    let done = put(&svc, &w.dir, &made, &actor, run.as_deref());
    if let Err(e) = &done
        && e.code == "NotThere"
    {
        return Err(refused(&e.code, e.message.clone()));
    }
    let out = w.dir.join("generated").join(ctx.id());
    or_wait(done, &w.dir, &out, &[], || {
        Landing::Edit(Box::new(Edit {
            actor,
            run_id,
            edit: What::Reframe(made),
        }))
    })
    .await
}

/// One shot as the clip shows it: timeline frames `[from, to)`.
struct Run<'a> {
    from: i64,
    to: i64,
    shot: &'a SourceShot,
}

fn runs<'a>(f: &Found, shots: &'a [SourceShot]) -> Vec<Run<'a>> {
    let mut out: Vec<Run> = vec![];
    for t in times(f) {
        let s = source_at(f, t);
        // The clip may have been drawn out since: what was not looked at goes with the shot beside it.
        let shot = (shots.iter().rev().find(|x| x.from <= s)).or(shots.first());
        let Some(shot) = shot else { break };
        match out.last_mut() {
            Some(r) if std::ptr::eq(r.shot, shot) => r.to = t + 1,
            _ => out.push(Run {
                from: t,
                to: t + 1,
                shot,
            }),
        }
    }
    out
}

/// What a shot does to a clip: its values by key time.
struct Moved {
    x: Samples,
    y: Samples,
    scale: Samples,
}

/// One number a timeline frame from `from` on, by the clip's own key time; frames that share one (slowed footage) give
/// the first one's.
fn by_key(f: &Found, from: i64, v: &[f64]) -> Samples {
    let all: BTreeMap<i64, f64> = (v.iter().enumerate())
        .rev()
        .map(|(i, v)| (clip_key_frame(&f.clip, from + i as i64 - f.clip.start), *v))
        .collect();
    all.into_iter().collect()
}

/// How many times larger the clip has to be over `r` for its picture to fill the frame; or, `whole`, to lie in it whole.
fn larger(f: &Found, r: &Run, whole: bool) -> f64 {
    let (w, h) = f.out_size;
    let sides = (r.from..r.to).map(|t| {
        let [l, u, right, b] = lies(f, &unmoved(f, t, 1.0));
        (w / (right - l).max(1e-9), h / (b - u).max(1e-9))
    });
    if whole {
        return sides.map(|(x, y)| x.min(y)).fold(f64::INFINITY, f64::min);
    }
    // What fills it already, give or take rounding, keeps its size.
    let k = sides.map(|(x, y)| x.max(y)).fold(1.0, f64::max);
    if k < 1.0 + 1e-4 { 1.0 } else { k }
}

/// How far a picture from `lo` to `hi` may be moved with the edges of a frame this wide on it. With no room to speak of
/// it stands in the middle.
fn room(lo: f64, hi: f64, side: f64) -> (f64, f64) {
    let (least, most) = (side / 2.0 - hi, -side / 2.0 - lo);
    if most - least < 1.0 {
        let mid = (least + most) / 2.0;
        return (mid, mid);
    }
    (least, most)
}

fn moved(f: &Found, r: &Run, steadying: &Steadying, whole: bool) -> Moved {
    let k = larger(f, r, whole);
    let (w, h) = f.out_size;
    let (mut across, mut down) = ((vec![], vec![]), (vec![], vec![]));
    let mut size = vec![];
    for t in r.from..r.to {
        let place = unmoved(f, t, k);
        let [left, top, right, bottom] = lies(f, &place);
        across.1.push(room(left, right, w));
        down.1.push(room(top, bottom, h));
        let source = source_at(f, t);
        let on = |x: f64, y: f64| {
            let p = steadying.to_shown(source, (x, y));
            let p = to_output(p, &place, f.out_size, f.src_size);
            ((p.0 - 0.5) * w, (p.1 - 0.5) * h)
        };
        let person = (!whole).then(|| seen::at(&r.shot.seen, source)).flatten();
        across.0.push(person.map(|s| on(s.x, s.y).0));
        down.0.push(person.map(|s| {
            let (a, b) = (on(s.x, s.top).1, on(s.x, s.bottom).1);
            if (b - a).abs() > TALL * h {
                a.min(b) + (0.5 - HEAD) * h
            } else {
                on(s.x, s.y).1
            }
        }));
        let key = clip_key_frame(&f.clip, t - f.clip.start) as f64;
        size.push(f.clip.transform.scale.at(key) * k);
    }
    let way = |(person, reach): &(Vec<Option<f64>>, Vec<(f64, f64)>), side: f64| {
        let shot = Shot {
            person,
            reach,
            zone: side * ZONE,
            keep: (side * KEEP.0, side * KEEP.1),
            brief: (f.fps * BRIEF).round() as usize,
            speed: Speeds {
                slow: side * SPEED.slow / f.fps,
                easy: side * SPEED.easy / f.fps,
                fast: side * SPEED.fast / f.fps,
            },
            soft: (f.fps * SOFT).round() as usize,
        };
        // Shown whole, or not seen in the part the clip shows now: the middle.
        camera::way(&shot).unwrap_or_else(|| reach.iter().map(|(a, b)| (a + b) / 2.0).collect())
    };
    Moved {
        x: by_key(f, r.from, &way(&across, w)),
        y: by_key(f, r.from, &way(&down, h)),
        scale: by_key(f, r.from, &size),
    }
}

/// `was` with other values over some stretches of the clip's own time (`clip`: its first and last key time), in order.
/// Each ends held, so that nothing slides over a cut; what is between them stays as it was. An eased curve that a stretch
/// cuts through goes on straight from there.
fn over(was: &Keyed, clip: (i64, i64), stretches: &[&Samples], near: f64, digits: i32) -> Keyed {
    let unit = 10f64.powi(digits);
    let key = |f: i64, v: f64| Key {
        f,
        v: (v * unit).round() / unit + 0.0,
        ease: None,
        r#in: None,
        out: None,
    };
    // Its own keys over `[from, to]`, with one at each end that another stretch begins at.
    let rest = |keys: &mut Vec<Key>, from: Option<i64>, to: Option<i64>| {
        let mut inside: Vec<Key> = match was {
            Keyed::Keys { keys } => (keys.iter())
                .filter(|k| from.is_none_or(|a| k.f >= a) && to.is_none_or(|b| k.f <= b))
                .copied()
                .collect(),
            Keyed::Num(_) => vec![],
        };
        let start = from.unwrap_or(clip.0);
        if inside.first().is_none_or(|k| k.f > start) {
            // The curve that came here from before begins here now.
            if let Some(k) = inside.first_mut() {
                k.r#in = None;
            }
            keys.push(key(start, was.at(start as f64)));
        }
        keys.extend(inside);
        let Some(end) = to else { return };
        if was.is_keyed() && keys.last().is_some_and(|k| k.f < end) {
            // And the one that goes on after it ends here: straight, or held.
            if let Some(k) = keys.last_mut().filter(|k| k.ease != Some(Ease::Hold)) {
                (k.ease, k.out) = (None, None);
            }
            keys.push(key(end, was.at(end as f64)));
        }
        if let Some(k) = keys.last_mut() {
            (k.ease, k.out) = (Some(Ease::Hold), None);
        }
    };
    let mut keys: Vec<Key> = vec![];
    let mut from: Option<i64> = None;
    for s in stretches {
        let (Some(first), Some(last)) = (s.first(), s.last()) else {
            continue;
        };
        if first.0 > from.unwrap_or(clip.0) {
            rest(&mut keys, from, Some(first.0 - 1));
        }
        keys.extend(fewest(s, near).iter().map(|&(f, v)| key(f, v)));
        if last.0 < clip.1
            && let Some(k) = keys.last_mut()
        {
            k.ease = Some(Ease::Hold);
        }
        from = Some(last.0 + 1);
    }
    if from.is_none_or(|f| f <= clip.1) {
        rest(&mut keys, from, None);
    }
    match keys.first().copied() {
        Some(k) if keys.iter().all(|o| (o.v - k.v).abs() < 1.5 / unit) => Keyed::Num(k.v),
        Some(_) => Keyed::Keys { keys },
        None => was.clone(),
    }
}

/// The clip once more under itself, filling the frame, and a blur over it: what shows beside a whole picture. Nothing
/// when it is there already.
fn behind(state: &State, f: &Found) -> Vec<Value> {
    let c = &f.clip;
    let there = (state.sequences.get(&f.sequence).into_iter())
        .flat_map(|s| s.tracks.iter().take_while(|t| t.id != f.track))
        .flat_map(|t| &t.items)
        .any(|i| match i {
            Item::Clip(o) => {
                (&o.asset, o.start, o.r#in, o.len()) == (&c.asset, c.start, c.r#in, c.len())
            }
            _ => false,
        });
    if there {
        return vec![];
    }
    let ((w, h), (sw, sh)) = (f.out_size, f.src_size);
    let fit = (w / sw).min(h / sh);
    let scale = ((w / (sw * fit)).max(h / (sh * fit)) * BEHIND * 1e4).round() / 1e4;
    let mut copy = json!({
        "type": "clip", "asset": c.asset, "start": c.start, "in": c.r#in, "out": c.out, "volumeDb": 0, "audio": false,
        "transform": { "x": 0, "y": 0, "scale": scale, "rotation": 0, "opacity": 1 } });
    for (k, v) in [("flipX", c.transform.flip_x), ("flipY", c.transform.flip_y)] {
        if let Some(v) = v {
            copy["transform"][k] = json!(v);
        }
    }
    if let Some(color) = &c.color {
        copy["color"] = json!(color);
    }
    if let Some(speed) = &c.speed {
        copy["speed"] = json!(speed);
    }
    for (k, v) in [
        ("speedFrom", c.speed_from),
        ("speedCut", c.speed_cut),
        ("duration", c.duration),
    ] {
        if let Some(v) = v {
            copy[k] = json!(v);
        }
    }
    let (under, blur) = (ovs_project::new_id("t"), ovs_project::new_id("t"));
    let track = |id: &str, name: &str| json!({ "op": "addTrack", "sequence": f.sequence, "kind": "video", "name": name, "id": id, "before": f.track });
    vec![
        track(&under, "Background"),
        track(&blur, "Background blur"),
        json!({ "op": "addItem", "sequence": f.sequence, "track": under, "item": copy }),
        json!({ "op": "addItem", "sequence": f.sequence, "track": blur, "item": {
            "type": "blur", "start": c.start, "duration": c.len(), "kind": "blur", "strength": 40,
            // A little over the frame: on a small preview its last column would lie between two pixels.
            "region": { "x": -OVER, "y": -OVER, "w": w + 2.0 * OVER, "h": h + 2.0 * OVER } } }),
    ]
}

/// What the answer says of a shot: what was done, and for one that was followed where another one stood too far away to
/// fit in (`apart`) and where nobody was seen for a while (`unseen`).
fn told(f: &Found, r: &Run, steadying: &Steadying, did: &str, keys: usize) -> Value {
    let sec = |t: i64| t as f64 / f.fps;
    let mut out = json!({ "item": f.clip.id, "fromSec": sec(r.from), "toSec": sec(r.to), "did": did, "keys": keys });
    if did != "followed" {
        return out;
    }
    let k = larger(f, r, false);
    let mut unseen: Vec<(i64, i64)> = vec![];
    for t in r.from..r.to {
        if seen::at(&r.shot.seen, source_at(f, t)).is_some() {
            continue;
        }
        match unseen.last_mut() {
            Some(u) if u.1 == t => u.1 = t + 1,
            _ => unseen.push((t, t + 1)),
        }
    }
    // Sped up, the clip may skip the very frame that was looked at: the nearest one it shows stands for it.
    let mut apart: Vec<i64> = vec![];
    for &(source, x, y) in &r.shot.others {
        let off = |t: &i64| (source_at(f, *t) - source).abs();
        let Some(t) = (r.from..r.to).min_by_key(off).filter(|t| off(t) <= NEXT) else {
            continue;
        };
        let Some(here) = seen::at(&r.shot.seen, source) else {
            continue;
        };
        let place = unmoved(f, t, k);
        let on = |x: f64, y: f64| {
            let p = steadying.to_shown(source, (x, y));
            to_output(p, &place, f.out_size, f.src_size)
        };
        let (p, q) = (on(here.x, here.y), on(x, y));
        if (p.0 - q.0).abs() > FAR || (p.1 - q.1).abs() > FAR {
            apart.push(t);
        }
    }
    apart.sort_unstable();
    apart.dedup();
    unseen.retain(|(a, b)| (b - a) as f64 >= UNSEEN * f.fps);
    if !apart.is_empty() {
        out["apart"] = apart.iter().map(|t| sec(*t)).collect();
    }
    if !unseen.is_empty() {
        out["unseen"] = (unseen.iter())
            .map(|(a, b)| json!({ "fromSec": sec(*a), "toSec": sec(*b) }))
            .collect();
    }
    out
}

/// Writes the keys, for the clips as they are now, in one edit.
pub(crate) fn put(
    svc: &ProjectService,
    project: &Path,
    made: &Reframed,
    actor: &Actor,
    run_id: Option<&str>,
) -> ApiResult<Value> {
    let (_, state) = svc.require_in(project)?;
    let whole = made.whole.is_some();
    let (mut ops, mut told_of) = (vec![], vec![]);
    for w in &made.clips {
        let Some(f) = w.clip.find(svc, project)?.filter(|f| !turns(&f.clip)) else {
            continue;
        };
        let steadying = Steadying::of(&f, shown(&f));
        let mut done: Vec<Moved> = vec![];
        for r in runs(&f, &w.shots).iter().filter(|r| !r.shot.other) {
            if !whole && r.shot.seen.is_empty() {
                told_of.push(told(&f, r, &steadying, "nobody", 0));
                continue;
            }
            let m = moved(&f, r, &steadying, whole);
            let keys = fewest(&m.x, NEAR).len().max(fewest(&m.y, NEAR).len());
            let did = if whole { "whole" } else { "followed" };
            told_of.push(told(&f, r, &steadying, did, keys));
            done.push(m);
        }
        if done.is_empty() {
            continue;
        }
        // Played backwards, the shots come in the other order in the clip's own time.
        done.sort_by_key(|m| m.x.first().map_or(0, |k| k.0));
        let ends = [0, f.clip.len() - 1].map(|t| clip_key_frame(&f.clip, t));
        let clip = (ends[0].min(ends[1]), ends[0].max(ends[1]));
        let t = &f.clip.transform;
        let all = |of: fn(&Moved) -> &Samples| done.iter().map(of).collect::<Vec<_>>();
        let mut patch = json!({});
        let x = over(&t.x, clip, &all(|m| &m.x), NEAR, 2);
        let y = over(&t.y, clip, &all(|m| &m.y), NEAR, 2);
        for (name, now, was) in [("x", x, &t.x), ("y", y, &t.y)] {
            if now != *was {
                patch[name] = json!(now);
            }
        }
        // Its size keeps its own keys where nothing had to be larger.
        let sized = |(k, v): &(i64, f64)| (t.scale.at(*k as f64) - v).abs() > 1e-6;
        if done.iter().flat_map(|m| &m.scale).any(sized) {
            patch["scale"] = json!(over(&t.scale, clip, &all(|m| &m.scale), NEAR_SIZE, 4));
        }
        if patch != json!({}) {
            ops.push(json!({ "op": "setItem", "sequence": f.sequence, "item": f.clip.id, "patch": { "transform": patch } }));
        }
        if made.whole == Some(true) {
            ops.extend(behind(&state, &f));
        }
    }
    if told_of.is_empty() {
        return Err(conflict(
            "NotThere",
            "The clip was changed meanwhile. Reframe it again.",
        ));
    }
    let keys: u64 = told_of.iter().filter_map(|s| s["keys"].as_u64()).sum();
    let mut out = json!({ "shots": told_of, "keys": keys });
    if !ops.is_empty() {
        let a = svc.apply_in(project, &ops, actor, run_id, Some("Reframe"))?;
        out["touched"] = json!(a.touched);
        out["rev"] = json!(a.rev);
        out["entryId"] = json!(a.entry_id);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(from: i64, v: &[f64]) -> Samples {
        (v.iter().enumerate())
            .map(|(i, v)| (from + i as i64, *v))
            .collect()
    }
    fn keys(k: &Keyed) -> Vec<(i64, f64, bool)> {
        match k {
            Keyed::Num(v) => vec![(-1, *v, false)],
            Keyed::Keys { keys } => (keys.iter())
                .map(|k| (k.f, k.v, k.ease == Some(Ease::Hold)))
                .collect(),
        }
    }

    #[test]
    fn a_clip_that_stands_still_all_through_gets_a_number() {
        let k = over(&Keyed::Num(0.0), (0, 9), &[&line(0, &[7.0; 10])], 0.5, 2);
        assert_eq!(k, Keyed::Num(7.0));
    }

    #[test]
    fn a_shot_ends_held_and_the_next_begins_where_it_belongs() {
        let a = line(0, &[0.0, 10.0, 20.0, 30.0, 40.0]);
        let b = line(5, &[-50.0; 5]);
        let k = over(&Keyed::Num(3.0), (0, 9), &[&a, &b], 0.5, 2);
        assert_eq!(
            keys(&k),
            [(0, 0.0, false), (4, 40.0, true), (5, -50.0, false)]
        );
        assert_eq!((k.at(4.9), k.at(5.0), k.at(9.0)), (40.0, -50.0, -50.0));
    }

    #[test]
    fn what_is_not_worked_on_stays_as_it_was() {
        // A plain number, before and after.
        let k = over(&Keyed::Num(3.0), (0, 19), &[&line(5, &[9.0; 5])], 0.5, 2);
        assert_eq!(keys(&k), [(0, 3.0, true), (5, 9.0, true), (10, 3.0, false)]);
        // Keys of its own: those inside go, the others stay, and it is where it was up to the cut and from the next on.
        let own: Keyed = serde_json::from_value(json!({ "keys": [
            { "f": 0, "v": 0 }, { "f": 10, "v": 100 }, { "f": 20, "v": 0, "ease": "inOut" }, { "f": 30, "v": 50 }] }))
        .unwrap();
        let k = over(&own, (0, 39), &[&line(5, &[7.0; 10])], 0.5, 2);
        assert_eq!(
            keys(&k),
            [
                (0, 0.0, false),
                (4, 40.0, true),
                (5, 7.0, true),
                (15, 50.0, false),
                (20, 0.0, false),
                (30, 50.0, false)
            ]
        );
        for f in [0, 2, 4, 15, 18, 20, 25, 28, 35] {
            let d = k.at(f as f64) - own.at(f as f64);
            assert!(d.abs() < 0.01, "at {f}");
        }
    }

    #[test]
    fn the_frame_never_leaves_the_picture() {
        assert_eq!(room(-1700.0, 1700.0, 1080.0), (-1160.0, 1160.0));
        // Cropped on one side, or no larger than the frame.
        assert_eq!(room(-700.0, 1700.0, 1000.0), (-1200.0, 200.0));
        assert_eq!(room(-500.2, 500.2, 1000.0), (0.0, 0.0));
    }
}
