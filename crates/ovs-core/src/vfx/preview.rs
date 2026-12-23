//! Masked preview proxies (spec § Using masks): the browser cannot mask a video with another frame-accurately, so
//! the core makes the clip's source with its mask applied, as VP9 with alpha at preview size, covering the mask's
//! whole range. Keyed by (source, mask, their files, invert, feather, grow); kept in the project cache, never in the project.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ovs_project::AssetKind;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{ffmpeg, unless_cancelled};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{JobError, JobSpec};
use crate::service::ProjectService;

/// The preview height of masked proxies (as normal proxies).
const HEIGHT: u32 = 540;
/// Masked proxies kept in a project (the newest; older ones are made again when needed).
const KEEP: usize = 24;

/// Deletes all but the `keep` newest finished proxies in `dir` (files still being written are left alone).
pub(crate) fn prune(dir: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut done: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            n.ends_with(".webm") && !n.ends_with(".part.webm")
        })
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    done.sort_by_key(|d| std::cmp::Reverse(d.0));
    for (_, p) in done.into_iter().skip(keep) {
        let _ = std::fs::remove_file(p);
    }
}

pub struct Ask {
    pub asset: String,
    pub mask: String,
    pub invert: bool,
    pub feather: f64,
    pub grow: f64,
}

/// The proxy's project-relative path. `files`: the size and time of the source's file and of the mask's. `sparse`: its source's pictures may come unevenly ([`ovs_media::Probe::sparse`]).
pub fn path_of(a: &Ask, files: &[Option<String>; 2], sparse: bool) -> String {
    // "709-2": files made before were BT.601, or kept an HDR clip's signal (see `ovs_media::Colours`); they are made
    // again when next shown. "held": those of a recording that stands still could show the picture after a cut.
    let how = if sparse { "709-2 held" } else { "709-2" };
    let h = Sha256::digest(format!(
        "{how}|{}|{}|{}|{}|{}|{files:?}",
        a.asset, a.mask, a.invert, a.feather, a.grow
    ));
    let key: String = h.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("cache/masked/{key}.webm")
}

/// `{state: "ready", key, path}`, or `{state: "making", job, key, path}` (one job per proxy).
pub fn ask(svc: &Arc<ProjectService>, a: Ask) -> ApiResult<Value> {
    let (dir, state) = svc.require()?;
    let src = state
        .project
        .assets
        .get(&a.asset)
        .ok_or_else(|| ApiError::not_found(format!("asset {} not found", a.asset)))?;
    let source = crate::import::resolve(&dir, &src.path);
    let image = src.kind == AssetKind::Image;
    let sparse = !image && ovs_media::picture_facts(&source).is_some_and(|f| f.sparse);
    let m = state
        .project
        .assets
        .get(&a.mask)
        .ok_or_else(|| ApiError::not_found(format!("mask {} not found", a.mask)))?;
    let mask_file = crate::import::resolve(&dir, &m.path);
    let files = [&source, &mask_file].map(|f| ovs_render::scene::file_stamp(f));
    let rel = path_of(&a, &files, sparse);
    let key = Path::new(&rel)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    if dir.join(&rel).is_file() {
        return Ok(json!({ "state": "ready", "key": key, "path": rel }));
    }
    let label = format!("Masked preview {key}");
    if let Some(j) = svc
        .jobs()
        .list()
        .into_iter()
        .find(|j| j.kind == "vfx-preview" && j.label == label && j.state.is_live())
    {
        return Ok(json!({ "state": "making", "job": j.id, "key": key, "path": rel }));
    }
    if m.role.as_deref() != Some("mask") || m.of.as_deref() != Some(a.asset.as_str()) {
        return Err(ApiError::invalid(format!(
            "{} is not a mask of {}",
            a.mask, a.asset
        )));
    }
    let clip_name = std::path::Path::new(&src.path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (from, to) = (m.mask_from_sec.unwrap_or(0.0), m.mask_to_sec.unwrap_or(0.0));
    let (fps, alpha, has_audio) = (state.project.fps, src.alpha == Some(true), src.has_audio);
    let dest = dir.join(&rel);
    let filters = ovs_render::compose::graph::mask_filters(a.invert, a.feather, a.grow).join(",");
    let job = svc.jobs().add(
        JobSpec::new("vfx-preview", label, true, move |ctx| async move {
            unless_cancelled(
                &ctx,
                make(
                    &source, &mask_file, &dest, from, to, fps, image, alpha, has_audio, &filters,
                ),
            )
            .await?;
            Ok(json!({ "path": dest.to_string_lossy() }))
        })
        .about(clip_name),
    );
    Ok(json!({ "state": "making", "job": job.id, "key": key, "path": rel }))
}

#[allow(clippy::too_many_arguments)]
async fn make(
    source: &Path,
    mask: &Path,
    dest: &Path,
    from: f64,
    to: f64,
    fps: f64,
    image: bool,
    alpha: bool,
    sound: bool,
    filters: &str,
) -> Result<(), JobError> {
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d).map_err(JobError::failed)?;
    }
    let mut args: Vec<std::ffi::OsString> = ovs_media::KEEP_FILTERS.map(Into::into).into();
    if alpha {
        args.extend(ovs_media::alpha_decoder_args(source));
    }
    let grid = if image {
        args.extend(["-loop", "1", "-framerate", &fps.to_string(), "-t", "1"].map(Into::into));
        format!("fps={fps}")
    } else {
        let frame = |sec: f64| (sec * fps).round() as i64;
        let r = ovs_media::read_shown(source, frame(from), frame(to - from).max(1), fps)
            .await
            .map_err(JobError::failed)?;
        args.extend(["-ss".into(), r.ss.into(), "-t".into(), r.t.into()]);
        format!("{},setpts=PTS-STARTPTS", r.filters.join(","))
    };
    args.extend(["-i".into(), source.as_os_str().to_owned()]);
    if image {
        args.extend(["-loop", "1", "-framerate", &fps.to_string(), "-t", "1"].map(Into::into));
    }
    args.extend(["-i".into(), mask.as_os_str().to_owned()]);
    if sound && !image {
        // Read for itself: the pictures may be read from long before.
        args.extend([
            "-ss".into(),
            format!("{from:.6}").into(),
            "-t".into(),
            format!("{:.6}", to - from).into(),
            "-i".into(),
            source.as_os_str().to_owned(),
        ]);
    }
    let colours = match ovs_media::probe(source).await {
        Ok(p) if !image => p.colours(),
        _ => ovs_media::Colours::Said,
    };
    let read = colours
        .read(Some(&format!("w=-2:h={HEIGHT}")))
        .map_err(JobError::failed)?;
    // Where the source's last picture stands still, so does the mask's of it.
    let held = if image {
        String::new()
    } else {
        let d = to - from;
        format!(",tpad=stop_mode=clone:stop_duration={d:.6},trim=duration={d:.6}")
    };
    let to = ovs_media::picture_to_709("yuva420p");
    let graph = format!(
        "[0:v]{grid},{read},format=rgba[s];[1:v]{filters},fps={fps}{held}[m];[m][s]scale2ref[mr][sr];[mr]format=gray[mg];[sr][mg]alphamerge,{to}[v]"
    );
    args.extend([
        "-filter_complex".into(),
        graph.into(),
        "-map".into(),
        "[v]".into(),
    ]);
    args.extend(
        [
            "-c:v",
            "libvpx-vp9",
            "-pix_fmt",
            "yuva420p",
            "-b:v",
            "0",
            "-crf",
            "34",
            "-deadline",
            "realtime",
            "-cpu-used",
            "8",
            "-row-mt",
            "1",
            "-g",
            "15",
            "-auto-alt-ref",
            "0",
        ]
        .map(Into::into),
    );
    if sound && !image {
        args.extend(["-map", "2:a?"].map(Into::into));
        args.extend(ovs_media::OPUS_ARGS.map(Into::into));
    }
    args.extend(["-shortest", "-f", "webm"].map(Into::into));
    ffmpeg(&args, dest).await?;
    if let Some(d) = dest.parent() {
        prune(d, KEEP);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn prune_keeps_the_newest() {
        let dir = std::env::temp_dir().join(format!("ovs-masked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..5 {
            let f = dir.join(format!("{i}.webm"));
            std::fs::write(&f, b"x").unwrap();
            let t =
                std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 + i);
            std::fs::File::options()
                .write(true)
                .open(&f)
                .unwrap()
                .set_modified(t)
                .unwrap();
        }
        std::fs::write(dir.join("keep.part.webm"), b"x").unwrap();
        super::prune(&dir, 2);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        left.sort();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(left, ["3.webm", "4.webm", "keep.part.webm"]);
    }
}
