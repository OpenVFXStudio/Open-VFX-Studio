//! The three effects built from masks (spec § The three effects): Subject on top, Replace background, Remove
//! object. Each lands as one history entry; when a mask must be made first, a job does it and then the edit.
use std::path::Path;
use std::sync::Arc;

use ovs_project::{Actor, AssetKind};
use serde_json::{Value, json};

use super::{
    After, Found, MadeFor, Method, Target, Vfx, choice, encode_mask, engine, ffmpeg_within,
    find_clip, made_with, parts, pick_model, resolve_target, unless_cancelled,
};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{Job, JobError, JobSpec};
use crate::landing::{Edit, Landing, What, or_wait, still_there};
use crate::models::Models;
use crate::models::pictures::REMOVE_OBJECT;
use crate::service::ProjectService;

/// The index of the clip's track in its sequence.
fn track_index(svc: &ProjectService, f: &Found) -> ApiResult<usize> {
    let (_, state) = svc.require()?;
    state
        .sequences
        .get(&f.sequence)
        .and_then(|s| s.tracks.iter().position(|t| t.id == f.track))
        .ok_or_else(|| ApiError::not_found(format!("track {} not found", f.track)))
}

/// The clip's mask JSON for `mask_asset` (its own settings when it had a mask, else the defaults).
fn mask_json(f: &Found, mask_asset: &str) -> Value {
    let (invert, feather, grow) = f
        .clip
        .mask
        .as_ref()
        .map(|m| (m.invert, m.feather, m.grow))
        .unwrap_or((false, 2.0, 0.0));
    json!({ "asset": mask_asset, "invert": invert, "feather": feather, "grow": grow })
}

/// Ops for Subject on top: an empty "Behind subject" track above the clip's (for titles), then a track holding a
/// masked, silent copy linked to the clip; the original keeps no mask (it is the background now).
fn on_top_ops(svc: &ProjectService, f: &Found, mask_asset: &str) -> ApiResult<Vec<Value>> {
    // Again on the same clip: the subject copy it already has takes the new mask (no second copy or tracks).
    let (_, state) = svc.require()?;
    let existing = state.sequences.get(&f.sequence).and_then(|sq| {
        sq.tracks
            .iter()
            .flat_map(|t| t.items.iter())
            .find_map(|it| match it {
                ovs_project::Item::Clip(c)
                    if c.linked_to.as_deref() == Some(f.clip.id.as_str()) =>
                {
                    Some(c.id.clone())
                }
                _ => None,
            })
    });
    if let Some(copy) = existing {
        let mut ops = vec![
            json!({ "op": "setItem", "sequence": f.sequence, "item": copy,
            "patch": { "mask": mask_json(f, mask_asset) } }),
        ];
        if f.clip.mask.is_some() {
            ops.push(json!({ "op": "setItem", "sequence": f.sequence, "item": f.clip.id, "patch": { "mask": null } }));
        }
        return Ok(ops);
    }
    let ti = track_index(svc, f)?;
    let track = ovs_project::new_id("t");
    let behind = ovs_project::new_id("t");
    let c = &f.clip;
    let mut copy = json!({
        "type": "clip", "asset": c.asset, "start": c.start, "in": c.r#in, "out": c.out, "volumeDb": c.volume_db,
        "transform": c.transform, "mask": mask_json(f, mask_asset), "audio": false, "linkedTo": c.id });
    // The copy looks like the original: colour and preset effects too (later edits follow through the link).
    if let Some(color) = &c.color {
        copy["color"] = json!(color);
    }
    if let Some(effects) = &c.effects {
        copy["effects"] = json!(effects);
    }
    // And its speed: the same map and length, so it shows the same source frame on every timeline frame.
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
    let mut ops = vec![
        // An empty track between, for titles and scenes behind the subject (a new track elsewhere goes on top).
        json!({ "op": "addTrack", "sequence": f.sequence, "kind": "video", "name": "Behind subject", "id": behind, "index": ti + 1 }),
        json!({ "op": "addTrack", "sequence": f.sequence, "kind": "video", "name": "Subject", "id": track, "index": ti + 2 }),
        json!({ "op": "addItem", "sequence": f.sequence, "track": track, "item": copy }),
    ];
    if c.mask.is_some() {
        ops.push(json!({ "op": "setItem", "sequence": f.sequence, "item": c.id, "patch": { "mask": null } }));
    }
    Ok(ops)
}

/// Ops for Replace background: the mask on the clip and `bg` on a new track below it, cut to the clip's length.
fn background_ops(
    svc: &ProjectService,
    f: &Found,
    mask_asset: &str,
    bg: &str,
) -> ApiResult<Vec<Value>> {
    let (_, state) = svc.require()?;
    let a = state
        .project
        .assets
        .get(bg)
        .ok_or_else(|| ApiError::not_found(format!("asset {bg} not found")))?;
    if a.kind == AssetKind::Audio {
        return Err(ApiError::invalid(format!("{bg} is sound, not a picture")));
    }
    let ti = track_index(svc, f)?;
    let track = ovs_project::new_id("t");
    // The clip's length on the timeline (a slowed clip lasts longer than its source range).
    let len = f.clip.len();
    let out = if a.kind == AssetKind::Image {
        len
    } else {
        len.min(a.duration_frames)
    };
    Ok(vec![
        json!({ "op": "setItem", "sequence": f.sequence, "item": f.clip.id, "patch": { "mask": mask_json(f, mask_asset) } }),
        json!({ "op": "addTrack", "sequence": f.sequence, "kind": "video", "name": "Background", "id": track, "index": ti }),
        json!({ "op": "addItem", "sequence": f.sequence, "track": track, "item": {
            // Picture only: a video background's sound would play over the clip's.
            "type": "clip", "asset": bg, "start": f.clip.start, "in": 0, "out": out.max(1), "volumeDb": 0, "audio": false,
            "transform": { "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 } } }),
    ])
}

/// Finishes an effect once its mask job made a mask: the mask asset and the effect's edit, as one entry. When it
/// cannot be applied (the clip changed, the run ended), the mask is offered as a plain mask on the clip.
#[allow(clippy::too_many_arguments)]
pub(super) fn finish(
    vfx: &Vfx,
    svc: &ProjectService,
    project: &Path,
    clip: &MadeFor,
    asset: Value,
    after: &After,
    actor: &Actor,
    run_id: Option<&str>,
) -> ApiResult<Value> {
    let Some(now) = clip.find(svc, project)? else {
        return Ok(super::gone());
    };
    let id = asset["id"].as_str().unwrap_or_default().to_string();
    let (ops, what) = match after {
        After::SubjectOnTop => (on_top_ops(svc, &now, &id), "Subject on top"),
        After::ReplaceBackground(bg) => (background_ops(svc, &now, &id, bg), "Replace background"),
        After::PutOnClip => unreachable!("handled by land_mask"),
    };
    let applied = ops.and_then(|mut ops| {
        ops.insert(0, json!({ "op": "addAsset", "asset": asset }));
        svc.apply_in(project, &ops, actor, run_id, Some(what))
    });
    match applied {
        Ok(_) => Ok(json!({ "applied": true, "effect": what })),
        // Refused (the run ended, a lock): the plain mask in the same run — refused too, it becomes an offer;
        // never applied outside the run that asked. (Another project open: this says so too.)
        Err(_) => super::apply_result(vfx, svc, project, clip, asset, actor, run_id),
    }
}

/// Subject on top. With a mask on the clip it is the edit now; else a mask job (a cut-out, or the target picked)
/// makes the mask and then the edit.
#[allow(clippy::too_many_arguments)]
pub fn subject_on_top(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    vfx: Arc<Vfx>,
    item: &str,
    sequence: Option<&str>,
    target: Option<&Target>,
    model: Option<&str>,
    actor: Actor,
    run_id: Option<String>,
) -> ApiResult<Value> {
    let f = find_clip(&svc, item, sequence)?;
    if let (Some(mask), None) = (&f.clip.mask, target) {
        let ops = on_top_ops(&svc, &f, &mask.asset)?;
        let a = svc.apply(
            &ops,
            &actor,
            run_id.as_deref(),
            Some("Subject on top"),
            None,
        )?;
        return Ok(json!({ "applied": true, "touched": a.touched }));
    }
    let method = if target.is_some() {
        Method::Select
    } else {
        Method::Cutout
    };
    let job = super::start_mask(
        m,
        svc,
        vfx,
        item,
        sequence,
        target,
        method,
        None,
        model,
        actor,
        run_id,
        After::SubjectOnTop,
    )?;
    Ok(json!(job))
}

/// Replace background with `bg` (an image or video of the project).
#[allow(clippy::too_many_arguments)]
pub fn replace_background(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    vfx: Arc<Vfx>,
    item: &str,
    sequence: Option<&str>,
    bg: &str,
    target: Option<&Target>,
    model: Option<&str>,
    actor: Actor,
    run_id: Option<String>,
) -> ApiResult<Value> {
    let f = find_clip(&svc, item, sequence)?;
    if let (Some(mask), None) = (&f.clip.mask, target) {
        let ops = background_ops(&svc, &f, &mask.asset, bg)?;
        let a = svc.apply(
            &ops,
            &actor,
            run_id.as_deref(),
            Some("Replace background"),
            None,
        )?;
        return Ok(json!({ "applied": true, "touched": a.touched }));
    }
    // Check the background before any work.
    background_ops(&svc, &f, "", bg)?;
    let method = if target.is_some() {
        Method::Select
    } else {
        Method::Cutout
    };
    let job = super::start_mask(
        m,
        svc,
        vfx,
        item,
        sequence,
        target,
        method,
        None,
        model,
        actor,
        run_id,
        After::ReplaceBackground(bg.to_string()),
    )?;
    Ok(json!(job))
}

/// Remove object: the target followed through the clip (SAM 2.1), painted out ([`choice`]) over the clip's range plus
/// handles, encoded with the source's sound for that range, imported, and the clip switched to it (one entry).
#[allow(clippy::too_many_arguments)]
pub fn remove_object(
    m: Arc<Models>,
    svc: Arc<ProjectService>,
    item: &str,
    sequence: Option<&str>,
    target: &Target,
    at_sec: Option<f64>,
    model: Option<&str>,
    actor: Actor,
    run_id: Option<String>,
) -> ApiResult<Job> {
    let f = find_clip(&svc, item, sequence)?;
    refuse_pairs(&svc, &f)?;
    let sam = pick_model(&m, "sam-mask")?;
    let painter = choice::choose(&m, REMOVE_OBJECT, model)?;
    let finder = match target {
        Target::What { .. } => Some(pick_model(&m, "detect")?),
        _ => None,
    };
    let hint = resolve_target(&svc, &f, Some(target), at_sec)?;
    let subject = f
        .src_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let label = format!("Remove object: {subject}");
    let size = (f.clip.out - f.clip.r#in).max(1) as f64;
    Ok(svc.clone().jobs().add(JobSpec::new("vfx-remove", label, true, move |ctx| async move {
        still_there(&f.dir)?;
        let rel = format!("generated/{}", ctx.id());
        let out = f.dir.join(&rel);
        let mut work = ovs_media::TempDir::at(out.clone()).map_err(JobError::failed)?;
        let mut hint = hint;
        let src = json!({ "path": f.src_path.to_string_lossy() });
        if let (Some(what), Some(finder)) = (hint.what.clone(), finder) {
            ctx.log(format!("Looking for \"{what}\"…"));
            let r = engine(&m, &ctx, &finder, &out.join("find"), json!({ "source": src, "query": what, "atSec": hint.at_sec }), (0.0, 0.05)).await?;
            let b: Vec<f64> = r["objects"][0]["box"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
            if b.len() != 4 {
                return Err(JobError::failed(format!("Nothing like \"{what}\" was found on that frame.")));
            }
            hint.r#box = Some([b[0], b[1], b[2], b[3]]);
        }
        let (from, to) = f.mask_range();
        let mut inputs = hint.inputs();
        inputs["source"] = src.clone();
        inputs["fromSec"] = json!(from);
        inputs["toSec"] = json!(to);
        inputs["fps"] = json!(f.fps);
        ctx.log(format!("Following it with {}…", sam.name));
        let r = engine(&m, &ctx, &sam, &out.join("track"), inputs, (0.05, 0.4)).await?;
        let mask = unless_cancelled(&ctx, encode_mask(&f, &out.join("track"), &format!("{rel}/track"), &r)).await?;
        let mask_path = f.dir.join(mask["path"].as_str().unwrap_or_default());
        ctx.log(format!("Painting it out with {}…", painter.name));
        let image = f.src_kind == AssetKind::Image;
        let file = if image { "clean.png" } else { "clean.mp4" };
        // The cleaned pictures, as ffmpeg takes them in.
        let clean = out.join("clean");
        let pictures: Vec<std::ffi::OsString> = if choice::by_runner(&painter, REMOVE_OBJECT) {
            let r = engine(&m, &ctx, &painter, &clean, json!({
                "source": src, "mask": { "path": mask_path.to_string_lossy() }, "maskFromSec": mask["maskFromSec"],
                "fromSec": from, "toSec": to, "fps": f.fps, "dilate": 8 }), (0.4, 0.9)).await?;
            if image {
                let name = r["files"][0].as_str().unwrap_or("clean.png");
                std::fs::copy(clean.join(name), out.join(file)).map_err(JobError::failed)?;
            }
            let frames = r["frames"].as_str().unwrap_or("frames/%05d.png");
            let fps = r["fps"].as_f64().unwrap_or(f.fps);
            vec!["-framerate".into(), fps.to_string().into(), "-i".into(), ovs_media::frame_pattern(&clean, frames)]
        } else {
            std::fs::create_dir_all(&clean).map_err(JobError::failed)?;
            let whole = clean.join("clean.mkv");
            parts::remove(&m, &ctx, &painter, &f, &mask_path, &clean, &whole, (0.4, 0.9)).await?;
            if image {
                parts::still(&ctx, &whole, &out.join(file)).await?;
            }
            // Its frame times are rounded to a millisecond: they are laid out anew.
            vec!["-r".into(), f.fps.to_string().into(), "-i".into(), whole.into()]
        };
        if !image {
            ctx.log("Encoding the cleaned video…".to_string());
            unless_cancelled(&ctx, encode_clean(&pictures, &f.src_path, from, to, &out.join(file))).await?;
        }
        work.keep();
        // Only the cleaned file is the result: the frames and the mask that found the object go.
        for step in ["clean", "find", "track"] {
            ovs_media::remove_dir_soon(&out.join(step));
        }
        let (clip, file) = (f.made_for(), format!("{rel}/{file}"));
        let done = land_cleaned(&svc, &f.dir, &clip, &file, from, &actor, run_id.as_deref()).await;
        or_wait(done, &f.dir, &out, std::slice::from_ref(&file), || {
            Landing::Edit(Box::new(Edit {
                actor,
                run_id,
                edit: What::Cleaned { made_for: clip, file: file.clone(), from_sec: from },
            }))
        })
        .await
        .map(|v| made_with(v, &painter))
    }).with_size(size).about(subject)))
}

/// What a finished removal ends with: the cleaned `file` (it starts at `from_sec` of the source) is imported and the clip
/// switched to it, showing the same picture. Only in `project`: 409 `ProjectChanged` when another is open.
pub(crate) async fn land_cleaned(
    svc: &Arc<ProjectService>,
    project: &Path,
    clip: &MadeFor,
    file: &str,
    from_sec: f64,
    actor: &Actor,
    run_id: Option<&str>,
) -> ApiResult<Value> {
    let paths = [file.to_string()];
    let assets = crate::import::import_media_batch(
        svc,
        Some(project),
        &paths,
        actor,
        run_id,
        |_, _| Default::default(),
        Vec::new,
    )
    .await?;
    let new = assets
        .first()
        .ok_or_else(|| ApiError::internal("the cleaned video was not imported"))?;
    // It is in the project from here on: what comes next is not tried again another time.
    let not = |reason: &str| Ok(json!({ "applied": false, "asset": new.id, "reason": reason }));
    let now = match clip.find(svc, project) {
        Ok(Some(now)) => now,
        Ok(None) => return not("the clip was deleted or shows another source"),
        Err(e) => return not(&e.message),
    };
    let c = &now.clip;
    let shift = if now.src_kind == AssetKind::Image {
        0
    } else {
        (from_sec * now.fps).round() as i64
    };
    let mut patch = json!({ "asset": new.id, "in": c.r#in - shift, "out": c.out - shift });
    // A clip with speed: its map starts at a source frame of the old file too.
    if let Some(from) = c.speed_from {
        patch["speedFrom"] = json!(from - shift);
    }
    let mut ops = vec![];
    if let Some(m) = &c.mask {
        // The mask comes along (a background replaced stays replaced): the cleaned video has the same picture, so the
        // same file serves, as a mask of the new asset, timed to it (it starts at `from_sec` of the old source).
        let moved = mask_for_cleaned(svc, &m.asset, &new.id, shift as f64 / now.fps);
        match moved {
            Some(a) => {
                patch["mask"] = json!({ "asset": a["id"], "invert": m.invert, "feather": m.feather, "grow": m.grow });
                ops.push(json!({ "op": "addAsset", "asset": a }));
            }
            None => patch["mask"] = Value::Null,
        }
    }
    ops.push(json!({ "op": "setItem", "sequence": now.sequence, "item": c.id, "patch": patch }));
    match svc.apply_in(project, &ops, actor, run_id, Some("Remove object")) {
        Ok(_) => Ok(json!({ "applied": true, "asset": new.id })),
        Err(e) => not(&e.message),
    }
}

/// The mask asset `mask` as a mask of the cleaned asset `cleaned`, whose source time is the old one less `shift_sec`:
/// a new asset record for the same file (none when the mask is gone).
fn mask_for_cleaned(
    svc: &ProjectService,
    mask: &str,
    cleaned: &str,
    shift_sec: f64,
) -> Option<Value> {
    let (_, state) = svc.require().ok()?;
    let old = state.project.assets.get(mask)?;
    let mut a = serde_json::to_value(old).ok()?;
    a["id"] = json!(ovs_project::new_id("a"));
    a["of"] = json!(cleaned);
    a["maskFromSec"] = json!(old.mask_from_sec.unwrap_or(0.0) - shift_sec);
    a["maskToSec"] = json!(old.mask_to_sec.unwrap_or(0.0) - shift_sec);
    Some(a)
}

/// Removal on a clip of a Subject-on-top pair would leave the other clip showing the object (or drop the copy's
/// mask): refused, saying how to go on.
fn refuse_pairs(svc: &ProjectService, f: &Found) -> ApiResult<()> {
    let (_, state) = svc.require()?;
    let linked = f.clip.linked_to.is_some()
        || state.sequences.get(&f.sequence).is_some_and(|s| {
            s.tracks.iter().flat_map(|t| &t.items).any(|i| match i {
                ovs_project::Item::Clip(c) => c.linked_to.as_deref() == Some(f.clip.id.as_str()),
                _ => false,
            })
        });
    if linked {
        return Err(ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "LinkedPair",
            format!(
                "{} is part of a Subject on top pair. Remove the object before Subject on top (undo it, remove, then do it again).",
                f.clip.id
            ),
        ));
    }
    Ok(())
}

/// The cleaned pictures (`-i` with its options) plus the source's sound for `from..to` → H.264 (OVS's encoder choice), else MPEG-4.
async fn encode_clean(
    pictures: &[std::ffi::OsString],
    source: &Path,
    from: f64,
    to: f64,
    dest: &Path,
) -> Result<(), JobError> {
    let h264 = ovs_media::detect_encoders()
        .await
        .map(|e| e.h264)
        .unwrap_or_default();
    let mut codecs: Vec<Vec<&str>> = Vec::new();
    if !h264.is_empty() {
        codecs.push(vec!["-c:v", h264.as_str(), "-b:v", "16M"]);
    }
    codecs.push(vec!["-c:v", "mpeg4", "-q:v", "2"]);
    let mut last = JobError::failed("no encoder");
    for codec in codecs {
        let mut args = pictures.to_vec();
        args.extend([
            "-ss".into(),
            format!("{from:.6}").into(),
            "-t".into(),
            format!("{:.6}", to - from).into(),
            "-i".into(),
            source.as_os_str().to_owned(),
            "-map".into(),
            "0:v".into(),
            "-map".into(),
            "1:a?".into(),
        ]);
        args.extend(codec.iter().map(Into::into));
        args.extend(
            ovs_media::rgb_to_709(codec[1], "yuv420p")
                .into_iter()
                .map(Into::into),
        );
        // No -shortest: the picture keeps every frame even when the sound (cut to the same range) is a little
        // shorter, as generated videos' often is; else a clip using the whole source no longer fits the cleaned file.
        args.extend(["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"].map(Into::into));
        // A hung encoder (seen once with NVENC) is stopped and the next one tried.
        let limit = std::time::Duration::from_secs_f64(60.0 + (to - from) * 10.0);
        match ffmpeg_within(&args, dest, limit).await {
            Ok(()) => return Ok(()),
            Err(e) => last = e,
        }
    }
    Err(last)
}
