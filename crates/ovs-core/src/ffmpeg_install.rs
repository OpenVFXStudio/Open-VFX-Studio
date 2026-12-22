//! OVS's own ffmpeg. Rendering, importing, proxies and waveforms need ffmpeg and ffprobe, and most people do not have
//! them, so the core installs a pinned build into `<OVS home>/runtime/ffmpeg` (nothing goes on the system), where
//! `ovs_media` finds it after an `OVS_FFMPEG` / `OVS_FFPROBE` override and before PATH.
//!
//! The build is an LGPL one from FFmpeg-Builds (static, Windows and Linux, x64 and arm64), checked against a SHA-256
//! pinned here. There is no such build for macOS: a Mac uses a system ffmpeg (e.g. Homebrew). The download address is
//! one constant, so a release can point it at an OVS-hosted mirror (dated builds do not stay on GitHub forever).
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::http::StatusCode;

use crate::agent_install::{InstallDeps, Progress, download_verified_with, unpack_as};
use crate::errors::{ApiError, ApiResult};
use crate::jobs::{JobError, JobSpec};
use crate::service::ProjectService;
use serde_json::json;

/// The ffmpeg build installed (its version string, as in the archive names).
pub const FFMPEG_BUILD: &str = "n8.1.4-4-g49be4137df";
/// Where the archives are downloaded from.
pub const FFMPEG_RELEASE_URL: &str =
    "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/autobuild-2026-12-06-12-40";

/// SHA-256 of `ffmpeg-{FFMPEG_BUILD}-{plat}-lgpl-8.1.{ext}`.
const FFMPEG_SHA256: [(&str, &str); 4] = [
    (
        "win64",
        "8d8012d85e54646f165500f2dd3553e916a9200fa37bdbdce6cf6f35ea1f4dc1",
    ),
    (
        "winarm64",
        "292d3d89557c1752a1bd68fc500fd108f752465e0b50177c529b249e0fe2e02b",
    ),
    (
        "linux64",
        "9740b38685700d9d66cee90398c201d1905839d4d0fc3f0f3af35fa89fb92425",
    ),
    (
        "linuxarm64",
        "c2fdfb54f8c4cd57339dbdc22fc85a0fcbedb2dcae3878cac522507d02093773",
    ),
];

/// One release archive: its file name, the folder it unpacks to, and its SHA-256 (hex).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FfmpegDist {
    pub archive: String,
    pub dir: String,
    pub sha256: String,
}

/// The archive for `os`/`arch` (`std::env::consts` names); `None` where there is no build (macOS).
pub fn ffmpeg_dist(os: &str, arch: &str) -> Option<FfmpegDist> {
    let (plat, ext) = match (os, arch) {
        ("windows", "x86_64") => ("win64", "zip"),
        ("windows", "aarch64") => ("winarm64", "zip"),
        ("linux", "x86_64") => ("linux64", "tar.xz"),
        ("linux", "aarch64") => ("linuxarm64", "tar.xz"),
        _ => return None,
    };
    let sha = FFMPEG_SHA256.iter().find(|(p, _)| *p == plat)?.1;
    let dir = format!("ffmpeg-{FFMPEG_BUILD}-{plat}-lgpl-8.1");
    Some(FfmpegDist {
        archive: format!("{dir}.{ext}"),
        dir,
        sha256: sha.to_string(),
    })
}

/// `<home>/runtime/ffmpeg`.
pub fn ffmpeg_root(home: &Path) -> PathBuf {
    home.join("runtime").join("ffmpeg")
}

/// Makes sure the pinned build is in `<home>/runtime/ffmpeg` (downloading, checking and unpacking it when missing or
/// another build), and returns its `bin` folder.
pub async fn ensure_ffmpeg(
    home: &Path,
    deps: &InstallDeps,
    log: &(dyn Fn(String) + Sync),
) -> ApiResult<PathBuf> {
    ensure_ffmpeg_with_progress(home, deps, log, Arc::new(|_| {})).await
}

/// [`ensure_ffmpeg`], reporting progress 0..=1: the download is the first 95%, unpacking the rest.
pub async fn ensure_ffmpeg_with_progress(
    home: &Path,
    deps: &InstallDeps,
    log: &(dyn Fn(String) + Sync),
    progress: Progress,
) -> ApiResult<PathBuf> {
    let root = ffmpeg_root(home);
    let marker = root.join("build.txt");
    let bin = root.join("bin");
    let installed = tokio::fs::read_to_string(&marker).await.ok();
    if installed.as_deref() == Some(FFMPEG_BUILD) && bin.is_dir() {
        return Ok(bin);
    }
    let dist = match &deps.ffmpeg_dist {
        Some(d) => d.clone(),
        None => ffmpeg_dist(std::env::consts::OS, std::env::consts::ARCH).ok_or_else(|| {
            ApiError::new(
                StatusCode::CONFLICT,
                "Unsupported",
                "Open VFX Studio has no ffmpeg build for this system; install ffmpeg (for example with Homebrew).",
            )
        })?,
    };
    let url = format!("{FFMPEG_RELEASE_URL}/{}", dist.archive);
    log(format!("Downloading ffmpeg ({FFMPEG_BUILD})…"));
    progress(0.0);
    let p = progress.clone();
    let bytes = download_verified_with(
        deps,
        &url,
        &dist.sha256,
        Some(Arc::new(move |f| p(f * 0.95))),
    )
    .await?;
    log("Unpacking ffmpeg…".to_string());
    let runtime = home.join("runtime");
    tokio::fs::create_dir_all(&runtime)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    unpack_as(&runtime, &dist.archive, bytes, &dist.dir, "ffmpeg")
        .await
        .map_err(|e| ApiError::internal(format!("Could not unpack ffmpeg: {e}")))?;
    // Not flushed: read back wrong, ffmpeg is only installed again.
    tokio::fs::write(&marker, FFMPEG_BUILD)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    progress(1.0);
    log("ffmpeg is installed.".to_string());
    Ok(bin)
}

/// Installs ffmpeg as a job ("Download ffmpeg", shown in the studio's Jobs tab). Returns the job id.
pub fn start_install_job(svc: &ProjectService, home: PathBuf, deps: InstallDeps) -> String {
    svc.jobs()
        .add(
            JobSpec::new("install", "Download ffmpeg", false, move |ctx| async move {
                let log = |l: String| ctx.log(l);
                let c = ctx.clone();
                ensure_ffmpeg_with_progress(&home, &deps, &log, Arc::new(move |f| c.progress(f)))
                    .await
                    .map(|bin| json!({ "bin": bin }))
                    .map_err(|e| JobError::Failed(e.message))
            })
            .about("ffmpeg"),
        )
        .id
}

/// Whether this core can use ffmpeg and ffprobe now (an override, OVS's own copy, or PATH).
pub fn ffmpeg_ready() -> bool {
    ovs_media::ffmpeg_path().is_ok() && ovs_media::ffprobe_path().is_ok()
}
