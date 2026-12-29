//! Scene pages (port of `packages/render/src/scene`): bundling a project's scene module into one self-contained page
//! (Task 9) and rendering it to video in a sandboxed headless Chrome (Task 10).
mod browser;
pub(crate) mod bundle;
pub mod net;
mod render_scene;
pub(crate) mod sandbox;
mod size;

pub use browser::{
    SceneBrowser, chrome_path, chrome_platform, clear_left_of, ended, resolve_chrome, scene_gpu,
    system_chrome_paths,
};
pub use bundle::{
    SCENE_LIBS, SceneBundle, at_head_start, bundle_scene, effect_header_end, effect_page_with_head,
    esbuild_path, import_map, opened_when_ready, resolve_esbuild,
};
pub use ovs_media::CancellationToken;
pub use render_scene::{
    GONE_JS, HOLD_TIMEOUT_MS, PreparedScene, SceneRenderOutput, SceneRenderReq, file_stamp,
    prepare_scene, render_prepared, render_scene, scene_pages_for, stable_stringify,
};
pub use sandbox::{
    SCENE_ASSET_BASE, SCENE_ORIGIN, SCENE_PAGE_URL, project_file_for, scene_page_url,
};
pub use size::scene_draw_size;

use sha2::{Digest, Sha256};
use std::fmt::Write as _;

#[derive(Debug, thiserror::Error)]
pub enum SceneError {
    /// The scene could not be bundled: a bad import, a syntax error, a scene path outside the project. The message
    /// names the importing file and the specifier where there is one.
    #[error("{0}")]
    Bundle(String),
    /// A tool the bundler needs (esbuild, the prebuilt scene runtime) is absent. The core maps this to
    /// `{error:{code:'MissingTool',message}}` (P8).
    #[error("{tool} not found{hint}")]
    MissingTool { tool: String, hint: String },
}

/// Errors of a scene render. `code()` is the wire code the core reports.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    /// Chrome, ffmpeg, esbuild or the scene runtime is absent (P8: `{error:{code:'MissingTool',message}}`).
    #[error("{tool} not found{hint}")]
    MissingTool { tool: String, hint: String },
    /// The scene threw or timed out at `frame` (TS `SceneError { code: 'SceneError', frame, message }`).
    #[error("{message}")]
    Scene { frame: u32, message: String },
    /// An effect page failed (stage 3): `path` is its project path (`effects/glow.html`; a failure of the effect
    /// host itself names every page of its chain), `frame` the clip frame it was drawing (`None`: while loading).
    #[error("{}", effect_text(path, *frame, message))]
    Effect {
        path: String,
        frame: Option<i64>,
        message: String,
    },
    /// The scene could not be bundled.
    #[error("{0}")]
    Bundle(String),
    #[error("aborted")]
    Cancelled,
    #[error("{0}")]
    BadRequest(String),
    /// Chrome failed to start, attach or answer.
    #[error("{0}")]
    Browser(String),
    #[error("{0}")]
    Ffmpeg(String),
    #[error(transparent)]
    Media(ovs_media::MediaError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// A timeline render's preflight failed (TS `PreflightFailure { code: 'Preflight', errors }`).
    #[error("{message}")]
    Preflight {
        message: String,
        errors: Vec<crate::preflight::PreflightError>,
    },
    /// The timeline cannot be resolved (a sequence cycle, an unknown sequence): code `Invalid`.
    #[error(transparent)]
    Invalid(#[from] crate::compose::resolve::ResolveError),
    #[error(transparent)]
    Graph(#[from] crate::compose::graph::GraphError),
}

impl RenderError {
    /// The wire error code: `MissingTool`, `SceneError`, `EffectError`, `Aborted`, `Preflight`, `Invalid` or
    /// `RenderError`.
    pub fn code(&self) -> &'static str {
        match self {
            RenderError::MissingTool { .. } => "MissingTool",
            RenderError::Scene { .. } => "SceneError",
            RenderError::Effect { .. } => "EffectError",
            RenderError::Cancelled => "Aborted",
            RenderError::Preflight { .. } => "Preflight",
            RenderError::Invalid(_) => "Invalid",
            _ => "RenderError",
        }
    }
}

/// How an effect error reads: the effect, the frame, what went wrong.
fn effect_text(path: &str, frame: Option<i64>, message: &str) -> String {
    match frame {
        Some(f) => format!("effect {path} failed at frame {f}: {message}"),
        None => format!("effect {path} failed: {message}"),
    }
}

impl From<SceneError> for RenderError {
    fn from(e: SceneError) -> Self {
        match e {
            SceneError::Bundle(m) => RenderError::Bundle(m),
            SceneError::MissingTool { tool, hint } => RenderError::MissingTool { tool, hint },
        }
    }
}

impl From<ovs_media::MediaError> for RenderError {
    fn from(e: ovs_media::MediaError) -> Self {
        match e {
            ovs_media::MediaError::MissingTool { tool } => {
                let hint = format!(" (set OVS_{} or put it on PATH)", tool.to_uppercase());
                RenderError::MissingTool { tool, hint }
            }
            ovs_media::MediaError::Cancelled => RenderError::Cancelled,
            other => RenderError::Media(other),
        }
    }
}

/// The OVS workspace above the running executable (dev and test builds run from `<repo>/target/...`): the first
/// ancestor of the executable's folder that holds `pnpm-workspace.yaml`. Never derived from the working directory, so
/// a release build started from an untrusted folder cannot be pointed at planted tools. Blocking.
pub fn dev_workspace_root() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    ovs_media::platform::workspace_root_from(exe.parent()?)
}

/// The prebuilt scene runtime when the caller passes none (P6): env `OVS_SCENE_RUNTIME`, else
/// `<exe dir>/scene-runtime.js`, else `packages/scene/dist/scene-runtime.js` in [`dev_workspace_root`]. The core
/// resolves its own path and passes it in (`SceneRenderReq::runtime_js`, `TimelineRenderReq::runtime_js`); this is
/// the default for direct library use and this crate's tests. When none exists the shipped path is returned so
/// `bundle_scene` reports `MissingTool` with a hint. Blocking.
pub fn scene_runtime_path() -> std::path::PathBuf {
    use std::path::{Path, PathBuf};
    if let Ok(v) = std::env::var("OVS_SCENE_RUNTIME")
        && !v.is_empty()
    {
        return PathBuf::from(v);
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf));
    let shipped = exe_dir.unwrap_or_default().join("scene-runtime.js");
    if shipped.is_file() {
        return shipped;
    }
    if let Some(root) = dev_workspace_root() {
        let dev = root.join("packages/scene/dist/scene-runtime.js");
        if dev.is_file() {
            return dev;
        }
    }
    shipped
}

/// Hex SHA-256 over `parts`, each followed by a NUL byte (same as the TS `sha(...parts)`).
pub fn sha(parts: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
        h.update([0u8]);
    }
    let mut out = String::with_capacity(64);
    for b in h.finalize().iter() {
        let _ = write!(out, "{b:02x}");
    }
    out
}
