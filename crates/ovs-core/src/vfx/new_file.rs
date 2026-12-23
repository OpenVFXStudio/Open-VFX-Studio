//! A new file a model made of what a clip shows (an object gone, a larger picture) in the clip's place: encoded with the
//! source's sound, imported, and the clip switched to it, showing the same moments.
use std::path::Path;
use std::sync::Arc;

use ovs_media::TempDir;
use ovs_project::{Actor, ApplyOpts, AssetKind, Item, State};
use ovs_render::smooth::SmoothReq;
use ovs_render::tone::ClipSoundReq;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{Found, MadeFor, ffmpeg_within};
use crate::errors::{ApiError, ApiResult};
use crate::import::resolve;
use crate::jobs::JobError;
use crate::landing::{Edit, Landing, What, or_wait};
use crate::models::folder_look::{drives, free_at};
use crate::service::ProjectService;

/// A file ready to take the place of a clip's source.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct New {
    made_for: MadeFor,
    /// In the project's folder.
    file: String,
    /// The second of the old source it starts at.
    from_sec: f64,
    /// The edit's name in the history.
    #[serde(default = "removal")]
    label: String,
    /// What is kept with the file in Media.
    #[serde(default)]
    pub meta: Map<String, Value>,
}

/// 409 `NoRoom` when the project's drive does not hold the `need` bytes that `what` takes while it works.
pub(crate) fn room(dir: &Path, need: f64, what: &str) -> ApiResult<()> {
    let free = free_at(dir, &drives()) as f64;
    if free >= need {
        return Ok(());
    }
    Err(ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "NoRoom",
        format!(
            "{what} needs about {:.0} GB free on the project's drive while it works, and {:.0} GB are.",
            (need / 1e9).ceil(),
            free / 1e9
        ),
    ))
}

/// What a landing.json written before other tools made files means.
fn removal() -> String {
    "Remove object".into()
}

impl New {
    pub fn of(f: &Found, file: String, from_sec: f64, label: &str) -> New {
        New {
            made_for: f.made_for(),
            file,
            from_sec,
            label: label.into(),
            meta: Map::new(),
        }
    }

    /// Puts it in the clip's place, or leaves it in the job's folder `out` for when its project is open again.
    pub async fn lands(
        self,
        svc: &Arc<ProjectService>,
        project: &Path,
        out: &Path,
        actor: Actor,
        run_id: Option<String>,
    ) -> Result<Value, JobError> {
        let done = self.put(svc, project, &actor, run_id.as_deref()).await;
        let files = [self.file.clone()];
        or_wait(done, project, out, &files, || {
            Landing::Edit(Box::new(Edit {
                actor,
                run_id,
                edit: What::Cleaned(self),
            }))
        })
        .await
    }

    /// Imports it and switches the clip to it. Only in `project`: 409 `ProjectChanged` when another is open.
    pub async fn put(
        &self,
        svc: &Arc<ProjectService>,
        project: &Path,
        actor: &Actor,
        run_id: Option<&str>,
    ) -> ApiResult<Value> {
        let assets = crate::import::import_media_batch(
            svc,
            Some(project),
            std::slice::from_ref(&self.file),
            actor,
            run_id,
            |_, _| self.meta.clone(),
            Vec::new,
        )
        .await?;
        let new = assets
            .first()
            .ok_or_else(|| ApiError::internal("the new file was not imported"))?;
        // It is in the project from here on: what comes next is not tried again another time.
        let from = (&new.id[..], self.from_sec);
        carry_sound(svc, project, &self.made_for, from).await;
        switch(
            svc,
            project,
            &self.made_for,
            from,
            &self.label,
            actor,
            run_id,
        )
    }
}

/// The asset `new` has the sound of the clip's source from second `from_sec` on: what Remove noise made of it goes along, so
/// that the clip can keep it. Where that cannot be done [`switch`] takes it off.
pub(super) async fn carry_sound(
    svc: &ProjectService,
    project: &Path,
    clip: &MadeFor,
    (new, from_sec): (&str, f64),
) {
    let Ok(Some(now)) = clip.find(svc, project) else {
        return;
    };
    let Ok((dir, state)) = svc.require_in(project) else {
        return;
    };
    let Some(a) = state.project.assets.get(new) else {
        return;
    };
    let req = ClipSoundReq::of(&state, &now.clip, now.src_path.clone());
    let Some(req) = req.filter(|r| r.tone.is_some_and(|t| t.clean.is_some())) else {
        return;
    };
    let (file, long) = (resolve(&dir, &a.path), a.duration_frames as f64 / now.fps);
    let work = TempDir::new_in(&dir.join("cache").join("sound"), "carry").await;
    if let Ok(work) = work {
        let part = (from_sec, long);
        let _ = ovs_render::clean::carry(&req, &dir, &file, part, work.path()).await;
    }
}

/// What of the clip `item` after `ops` was made for its old file and is not there for the new one: its name in the answer,
/// for an agent, and the patch that takes it off.
fn left_behind(
    svc: &ProjectService,
    project: &Path,
    (sequence, item): (&str, &str),
    ops: &[Value],
    actor: &Actor,
) -> Vec<(&'static str, &'static str, Value)> {
    let Ok((dir, state)) = svc.require_in(project) else {
        return vec![];
    };
    // An edit that cannot be made says so itself.
    let mut next = State::clone(&state);
    if ovs_project::apply_json(&mut next, actor, ops, ApplyOpts::default()).is_err() {
        return vec![];
    }
    let items = (next.sequences.get(sequence).into_iter()).flat_map(|q| &q.tracks);
    let Some(Item::Clip(c)) = (items.flat_map(|t| &t.items)).find(|i| i.id() == item) else {
        return vec![];
    };
    let Some(a) = next.project.assets.get(&c.asset) else {
        return vec![];
    };
    let mut off = vec![];
    let sound = ClipSoundReq::of(&next, c, resolve(&dir, &a.path));
    if sound.is_some_and(|r| ovs_render::clean::of(&r, &dir).is_err()) {
        let patch = json!({ "sound": { "clean": 0, "oneVoice": null } });
        off.push(("noise", "noise removal (remove_noise)", patch));
    }
    let slow = SmoothReq::on(&next, c, &dir.to_string_lossy());
    if slow.is_some_and(|r| !matches!(r.find(&dir), Ok(Some(_)))) {
        let patch = json!({ "smooth": null });
        off.push(("smooth", "smooth slow motion (set_speed)", patch));
    }
    off
}

/// The clip shows the asset `new`, which starts at second `from_sec` of its old source, as one edit named `label`; in its run
/// while that is open. What was made for the old file and cannot stay goes in the same edit: `takenOff` (`noise`, `smooth`)
/// and a `note` say so. Blocking.
pub(super) fn switch(
    svc: &ProjectService,
    project: &Path,
    clip: &MadeFor,
    (new, from_sec): (&str, f64),
    label: &str,
    actor: &Actor,
    run_id: Option<&str>,
) -> ApiResult<Value> {
    let not = |reason: &str| Ok(json!({ "applied": false, "asset": new, "reason": reason }));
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
    let mut patch = json!({ "asset": new, "in": c.r#in - shift, "out": c.out - shift });
    // A clip with speed: its map starts at a source frame of the old file too.
    if let Some(from) = c.speed_from {
        patch["speedFrom"] = json!(from - shift);
    }
    let mut ops = vec![];
    if let Some(m) = &c.mask {
        // The mask comes along (a background replaced stays replaced): the new file has the same picture, so the same
        // mask file serves, as a mask of the new asset, timed to it (it starts at `from_sec` of the old source).
        match mask_for(svc, &m.asset, new, shift as f64 / now.fps) {
            Some(a) => {
                patch["mask"] = json!({ "asset": a["id"], "invert": m.invert, "feather": m.feather, "grow": m.grow });
                ops.push(json!({ "op": "addAsset", "asset": a }));
            }
            None => patch["mask"] = Value::Null,
        }
    }
    let set = |patch: &Value| json!({ "op": "setItem", "sequence": now.sequence, "item": c.id, "patch": patch });
    ops.push(set(&patch));
    let off = left_behind(svc, project, (&now.sequence, &c.id), &ops, actor);
    ops.extend(off.iter().map(|(_, _, patch)| set(patch)));
    // Whoever asked wanted it on the clip: it goes there after its run ended, too.
    let run = svc.open_run(run_id);
    if let Err(e) = svc.apply_in(project, &ops, actor, run.as_deref(), Some(label)) {
        return not(&e.message);
    }
    let mut out = json!({ "applied": true, "asset": new });
    if !off.is_empty() {
        let names: Vec<_> = off.iter().map(|(_, name, _)| *name).collect();
        out["takenOff"] = off.iter().map(|(k, _, _)| *k).collect();
        out["note"] = json!(format!(
            "Taken off, since it was made for the old file: {}.",
            names.join(", ")
        ));
    }
    Ok(out)
}

/// The mask asset `mask` as a mask of the asset `new`, whose source time is the old one less `shift_sec`: a new asset record
/// for the same file (none when the mask is gone).
fn mask_for(svc: &ProjectService, mask: &str, new: &str, shift_sec: f64) -> Option<Value> {
    let (_, state) = svc.require().ok()?;
    let old = state.project.assets.get(mask)?;
    let mut a = serde_json::to_value(old).ok()?;
    a["id"] = json!(ovs_project::new_id("a"));
    a["of"] = json!(new);
    a["maskFromSec"] = json!(old.mask_from_sec.unwrap_or(0.0) - shift_sec);
    a["maskToSec"] = json!(old.mask_to_sec.unwrap_or(0.0) - shift_sec);
    Some(a)
}

/// The new pictures (`-i` with its options) of `size` plus the source's sound for `from..to` → H.264 (OVS's encoder choice),
/// else MPEG-4.
pub(super) async fn encode(
    pictures: &[std::ffi::OsString],
    source: &Path,
    (from, to): (f64, f64),
    size: (f64, f64),
    dest: &Path,
) -> Result<(), JobError> {
    let h264 = ovs_media::detect_encoders()
        .await
        .map(|e| e.h264)
        .unwrap_or_default();
    let rate = rate(size);
    let mut codecs: Vec<Vec<&str>> = Vec::new();
    if !h264.is_empty() {
        codecs.push(vec!["-c:v", h264.as_str(), "-b:v", &rate]);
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
        // shorter, as generated videos' often is; else a clip using the whole source no longer fits the new file.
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

/// 16 Mbit/s up to full HD, and more for a larger picture by its pixels.
fn rate((w, h): (f64, f64)) -> String {
    format!("{:.0}M", 16.0 * (w * h / (1920.0 * 1088.0)).max(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_larger_picture_gets_more_bits() {
        let of = |w, h| rate((w, h));
        assert_eq!(
            (of(320.0, 180.0), of(1920.0, 1080.0)),
            ("16M".into(), "16M".into())
        );
        assert_eq!(of(3840.0, 2160.0), "64M");
    }

    #[test]
    fn a_result_that_waits_from_before_is_a_removal() {
        let old = json!({ "kind": "cleaned", "madeFor": { "sequence": "s", "item": "c", "source": "a" },
            "file": "generated/x/clean.mp4", "fromSec": 1.5 });
        let What::Cleaned(new) = serde_json::from_value(old).unwrap() else {
            panic!();
        };
        assert_eq!(
            (&new.label[..], new.from_sec, new.meta.len()),
            ("Remove object", 1.5, 0)
        );
    }
}
