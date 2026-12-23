//! Upscale (spec: Open-VFX-Studio-dev specs/2026-12-23-job-upscale.md): what a clip shows and a second on both sides, drawn
//! larger by a model that keeps the contract of [`crate::models::pictures`], in the clip's place. The clip looks as large as
//! before: a layer is fitted by its shape, and nothing on a clip is measured in pixels of its source.
use std::path::Path;
use std::sync::Arc;

use ovs_project::{Actor, Asset, AssetKind, State};
use ovs_render::compose::values::clip_values_at;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Found, choice, find_clip, made_with, new_file, parts, unless_cancelled};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{JobError, JobSpec};
use crate::landing::still_there;
use crate::models::Models;
use crate::models::contract::version;
use crate::models::folder_look::{drives, free_at};
use crate::models::pictures::{LONGEST, UPSCALE};
use crate::service::ProjectService;

/// The kind of its jobs.
const KIND: &str = "vfx-upscale";
/// Less than this much larger is not worth a model's time.
const LEAST: f64 = 1.1;
const MOST: f64 = 4.0;
/// Its entry in the new file's `meta`.
const MADE: &str = "upscaled";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Size {
    /// No pixel of the clip is stretched where it stands.
    #[serde(rename = "project")]
    Project,
    #[serde(rename = "2x")]
    Two,
    #[serde(rename = "4x")]
    Four,
}

/// `src` made `by` times as large, both sides even; none when that is hardly larger.
fn times((w, h): (f64, f64), by: f64) -> Option<(u32, u32)> {
    let side = |v: f64| ((v * by / 2.0).round() as u32) * 2;
    (by >= LEAST).then(|| (side(w), side(h)))
}

/// How many pixels of the frame a pixel of the clip's source covers where the clip is largest.
fn stretch(f: &Found) -> f64 {
    let (len, c) = (f.clip.len().max(1), &f.clip);
    let largest = (0..len)
        .step_by((len as usize / 600).max(1))
        .chain([len - 1])
        .map(|k| {
            let v = clip_values_at(c, (c.start + k) as f64);
            v.scale.abs() * v.scale_x.abs().max(v.scale_y.abs())
        })
        .fold(0.0, f64::max);
    let fitted = (f.out_size.0 / f.src_size.0).min(f.out_size.1 / f.src_size.1);
    fitted * largest * c.steady.map_or(1.0, |s| s.zoom)
}

/// The size a choice means for this clip; none when it is hardly larger, or too large.
fn wanted(f: &Found, size: Size) -> Option<(u32, u32)> {
    let room = f64::from(LONGEST) / f.src_size.0.max(f.src_size.1);
    match size {
        Size::Project => times(f.src_size, stretch(f).min(MOST).min(room)),
        Size::Two | Size::Four => {
            let by = if size == Size::Two { 2.0 } else { MOST };
            (by <= room).then(|| times(f.src_size, by)).flatten()
        }
    }
}

/// Millions of pixels made: what the time of a job goes by.
fn megapixels((w, h): (u32, u32), frames: usize) -> f64 {
    f64::from(w) * f64::from(h) * frames as f64 / 1e6
}

/// Whether a clip's source can be made larger at all: a new file holds no transparency.
fn see_through(state: &State, f: &Found) -> bool {
    (state.project.assets.get(&f.clip.asset)).is_some_and(|a| a.alpha == Some(true))
}

/// The file `r` made before of the same source in the same size, when it still holds all the clip shows, and the source
/// second it starts at.
fn made_before<'a>(
    dir: &Path,
    state: &'a State,
    f: &Found,
    by: &str,
    size: (u32, u32),
) -> Option<(&'a str, f64)> {
    let holds = |a: &Asset| -> Option<f64> {
        let m = a.meta.get(MADE)?;
        let (from, to) = (m["from"].as_i64()?, m["to"].as_i64()?);
        let same = m["of"] == f.clip.asset.as_str()
            && m["by"] == by
            && (a.width, a.height) == (Some(size.0.into()), Some(size.1.into()))
            && (f.src_kind == AssetKind::Image || from <= f.clip.r#in && f.clip.out <= to)
            && crate::import::resolve(dir, &a.path).is_file();
        same.then_some(from as f64 / f.fps)
    };
    (state.project.assets.values()).find_map(|a| Some((a.id.as_str(), holds(a)?)))
}

/// `{from, sizes: {project, 2x, 4x}, seeThrough}`: how large the clip's source is, and can be made (`[w, h]`, null when that is
/// not offered).
pub fn status(svc: &ProjectService, item: &str, sequence: Option<&str>) -> ApiResult<Value> {
    let f = find_clip(svc, item, sequence)?;
    let (_, state) = svc.require()?;
    let alpha = see_through(&state, &f);
    let mut sizes = json!({});
    for (name, size) in [("project", Size::Project), ("2x", Size::Two), ("4x", Size::Four)] {
        sizes[name] = json!(wanted(&f, size).filter(|_| !alpha));
    }
    Ok(json!({ "from": f.src_size, "sizes": sizes, "seeThrough": alpha }))
}

fn refused(f: &Found, size: Size, alpha: bool) -> ApiError {
    let (w, h) = f.src_size;
    ApiError::invalid(if alpha {
        "This clip's file has see-through parts, which an upscaled one would lose: it cannot be upscaled.".into()
    } else if size == Size::Project {
        format!(
            "The clip has enough pixels where it stands ({w} x {h}). For more, for a zoom to come, say size \"2x\" or \"4x\"."
        )
    } else {
        format!("That would make a side of {w} x {h} longer than {LONGEST} pixels: take a smaller size.")
    })
}

/// 409 `NoRoom` when the drive does not hold what the work needs: the whole result without loss, and a part of it twice.
fn room(dir: &Path, size: (u32, u32), frames: usize) -> ApiResult<()> {
    let raw = megapixels(size, frames) * 3e6;
    let need = raw * 0.6 + raw.min(1.5e9);
    let free = free_at(dir, &drives()) as f64;
    if free >= need {
        return Ok(());
    }
    Err(ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "NoRoom",
        format!(
            "Upscaling this clip needs about {:.0} GB free on the project's drive while it works, and {:.0} GB are.",
            (need / 1e9).ceil(),
            free / 1e9
        ),
    ))
}

/// Upscale: the job, or at once `{applied, asset, model}` when the same model made the same before. Blocking.
#[allow(clippy::too_many_arguments)]
pub fn start(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    item: &str,
    sequence: Option<&str>,
    size: Size,
    model: Option<&str>,
    actor: Actor,
    run_id: Option<String>,
) -> ApiResult<Value> {
    let f = find_clip(&svc, item, sequence)?;
    let (dir, state) = svc.require()?;
    let alpha = see_through(&state, &f);
    let to = (wanted(&f, size).filter(|_| !alpha)).ok_or_else(|| refused(&f, size, alpha))?;
    let r = choice::choose(&m, UPSCALE, model)?;
    let by = version(&r);
    if let Some((asset, from)) = made_before(&dir, &state, &f, &by, to) {
        let run = run_id.as_deref();
        let done = new_file::switch(
            &svc,
            &dir,
            &f.made_for(),
            (asset, from),
            "Upscale",
            &actor,
            run,
        )?;
        return Ok(made_with(done, &r));
    }
    let over = parts::range(&f);
    room(&dir, to, over.frames)?;
    let subject = (f.src_path.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let label = format!("Upscale: {subject}");
    let work = megapixels(to, over.frames);
    let jobs = svc.clone();
    let spec = JobSpec::new(KIND, label, true, move |ctx| async move {
        still_there(&f.dir)?;
        let rel = format!("generated/{}", ctx.id());
        let out = f.dir.join(&rel);
        let mut folder = ovs_media::TempDir::at(out.clone()).map_err(JobError::failed)?;
        ctx.log(format!(
            "Making it {} x {} with {}…",
            to.0, to.1, r.name
        ));
        let steps = out.join("work");
        std::fs::create_dir_all(&steps).map_err(JobError::failed)?;
        let whole = steps.join("whole.mkv");
        parts::larger(&m, &ctx, &r, &f, to, &steps, &whole, (0.0, 0.95)).await?;
        let image = f.src_kind == AssetKind::Image;
        let file = if image { "upscaled.png" } else { "upscaled.mp4" };
        let from = if image { 0.0 } else { over.first as f64 / f.fps };
        if image {
            parts::still(&ctx, &whole, &out.join(file)).await?;
        } else {
            ctx.log("Encoding the new video…".to_string());
            // Its frame times are rounded to a millisecond: they are laid out anew.
            let pictures = ["-r".into(), f.fps.to_string().into(), "-i".into(), whole.into()];
            let span = (from, from + over.frames as f64 / f.fps);
            let size = (f64::from(to.0), f64::from(to.1));
            unless_cancelled(
                &ctx,
                new_file::encode(&pictures, &f.src_path, span, size, &out.join(file)),
            )
            .await?;
        }
        folder.keep();
        ovs_media::remove_dir_soon(&steps);
        let mut new = new_file::New::of(&f, format!("{rel}/{file}"), from, "Upscale");
        let end = over.first + over.frames as i64;
        new.meta.insert(
            MADE.into(),
            json!({ "of": f.clip.asset, "by": by, "from": over.first, "to": end }),
        );
        (new.lands(&svc, &f.dir, &out, actor, run_id).await).map(|v| made_with(v, &r))
    })
    .with_size(work)
    .about(subject);
    Ok(json!(jobs.jobs().add(spec)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sides_are_even_and_a_little_larger_is_none() {
        assert_eq!(times((853.0, 480.0), 2.0), Some((1706, 960)));
        assert_eq!(times((479.0, 319.0), 1.5), Some((718, 478)));
        assert_eq!(times((1920.0, 1080.0), 1.05), None);
    }
}
