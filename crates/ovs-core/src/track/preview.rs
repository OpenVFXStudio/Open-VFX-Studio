//! The steadied file the preview plays a clip from, masked as the clip is: made once by the render's own code, kept in
//! the project's cache. Until it is there the clip plays as it was filmed.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use ovs_project::{AssetKind, Mask, Steady};
use ovs_render::RenderError;
use ovs_render::effects::{SteadiedProxy, steadied_proxy};
use ovs_render::speed_media::touch;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::errors::{ApiError, ApiResult};
use crate::jobs::{JobError, JobSpec};
use crate::service::ProjectService;

/// Steadied files kept in a project (the newest; older ones are made again when needed).
const KEEP: usize = 48;

/// Files whose job failed this session, with why: not tried again at every look.
static FAILED: LazyLock<Mutex<HashMap<PathBuf, String>>> = LazyLock::new(Default::default);

pub struct Ask {
    pub asset: String,
    /// Source frames `[from, to)`, held to the file's.
    pub range: (i64, i64),
    pub steady: Steady,
    pub mask: Option<Mask>,
}

/// `{state: "ready", path}`, `{state: "making", job, path}` (one job a file) or `{state: "unavailable", message}`.
pub async fn ask(svc: &Arc<ProjectService>, a: Ask) -> ApiResult<Value> {
    let (dir, state) = svc.require()?;
    let src = (state.project.assets.get(&a.asset))
        .ok_or_else(|| ApiError::not_found(format!("asset {} not found", a.asset)))?;
    if src.kind != AssetKind::Video {
        return Err(ApiError::invalid(format!("{} is not a video", a.asset)));
    }
    let range = (a.range.0.max(0), a.range.1.min(src.duration_frames));
    if range.1 <= range.0 {
        return Err(ApiError::invalid(format!(
            "from and to: the file has frames 0 to {}",
            src.duration_frames
        )));
    }
    let alpha = a.mask.is_some() || src.alpha == Some(true);
    let ext = ovs_media::proxy_ext(alpha, false).await;
    let height = crate::import::proxy_height_of(&dir, state.project.height, src);
    let file = crate::import::resolve(&dir, &src.path);
    let stamp = ovs_render::scene::file_stamp(&file).unwrap_or_default();
    let mut what = json!([
        "steady-2",
        a.asset,
        stamp,
        range,
        a.steady,
        a.mask,
        state.project.fps,
        height,
        ext
    ]);
    // Those of a file whose pictures end early or stand still for long were read another way before.
    let facts = ovs_media::picture_facts(&file);
    let early = |end: f64| range.1 > ovs_media::last_frame(end, state.project.fps) + 1;
    if facts.is_some_and(|f| f.sparse || f.pictures_end.is_some_and(early))
        && let Some(w) = what.as_array_mut()
    {
        w.push(json!("held-2"));
    }
    let hash = Sha256::digest(what.to_string());
    let key: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
    let rel = format!("cache/steady/{key}.{ext}");
    let dest = dir.join(&rel);
    if dest.is_file() {
        touch(&dest);
        return Ok(json!({ "state": "ready", "path": rel }));
    }
    let failed = |d: &Path| (FAILED.lock().unwrap_or_else(|e| e.into_inner()).get(d)).cloned();
    if let Some(why) = failed(&dest) {
        return Ok(json!({ "state": "unavailable", "message": why }));
    }
    let (w, h) = facts.map_or((16, 9), |f| f.shown);
    let width = (f64::from(height) * f64::from(w) / f64::from(h.max(1))).round() as u32;
    let encoder = (ovs_media::h264_for(width, height).await).unwrap_or_default();
    let subject = (file.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let spec = JobSpec::new(
        super::PREVIEW_KIND,
        format!("Steadied preview {key}"),
        false,
        move |ctx| async move {
            let c = ctx.clone();
            let made = steadied_proxy(SteadiedProxy {
                project_dir: dir,
                state,
                asset: a.asset,
                range,
                steady: a.steady,
                mask: a.mask,
                height,
                encoder,
                dest: dest.clone(),
                cancel: ctx.cancel_token(),
                progress: Some(Box::new(move |f| c.progress(f))),
            })
            .await;
            match made {
                Ok(()) => {}
                Err(RenderError::Cancelled) => return Err(JobError::Cancelled),
                // Another maker (a second window) finished the same file first.
                Err(_) if dest.is_file() => {}
                Err(e) => {
                    let mut all = FAILED.lock().unwrap_or_else(|e| e.into_inner());
                    all.insert(dest, e.to_string());
                    return Err(JobError::failed(e));
                }
            }
            if let Some(folder) = dest.parent() {
                for ext in ["mp4", "webm"] {
                    let none = HashSet::new();
                    crate::speed_routes::prune(folder, ext, KEEP, u64::MAX, Duration::ZERO, &none);
                }
            }
            Ok(json!({ "path": dest.to_string_lossy() }))
        },
    )
    .with_size((range.1 - range.0) as f64)
    .about(subject);
    let (job, _) = svc.jobs().add_unique(spec);
    Ok(json!({ "state": "making", "job": job.id, "path": rel }))
}
