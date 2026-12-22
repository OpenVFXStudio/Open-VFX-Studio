//! ffmpeg/ffprobe tooling: tool lookup, probing, preview proxies, thumbnail sheets, waveforms, encoder detection.
//! Output formats match the TypeScript `@ovs/media` package exactly (the studio and core read them).

mod atomic;
mod bin;
mod encoders;
pub mod grid;
mod hwdecode;
pub mod js;
mod loudness;
pub mod platform;
mod probe;
mod proxy;
mod remux;
mod reverse;
mod thumbs;
mod waveform;

pub use atomic::{TempDir, with_temp_output};
pub use bin::{
    ProgressFn, RunOpts, RunOutput, ffmpeg_path, ffprobe_path, managed_tool, resolve_tool, run,
    shipped_tool,
};
pub use encoders::{
    Encoders, H264_CANDIDATES, detect_encoders, h264_encoder, pick_h264, proxy_encoder_args,
};
pub use grid::{GridRead, grid_lead, grid_read};
pub use loudness::{Loudness, measure_loudness, measure_loudness_span};
pub use probe::{MediaKind, Probe, probe};
pub use proxy::{OPUS_ARGS, ProxyOpts, alpha_decoder_args, make_proxy, proxy_ext};
pub use remux::{final_name, remux};
pub use reverse::{ReverseOpts, reverse_range};

/// An ffmpeg numbered-file pattern (`frames/%05d.png`) under `dir`: a `%` in the folder's own name is written `%%`,
/// so a project folder like "100% 프로젝트" still works.
pub fn frame_pattern(dir: &std::path::Path, pattern: &str) -> std::ffi::OsString {
    let d = dir.to_string_lossy().replace('%', "%%");
    std::ffi::OsString::from(format!("{d}{}{pattern}", std::path::MAIN_SEPARATOR))
}
pub use thumbs::{SheetPlan, ThumbOpts, ThumbPlan, ThumbSheet, make_thumbs, plan_sheets};
pub use tokio_util::sync::CancellationToken;
pub use waveform::make_waveform;

pub(crate) use js::js_num;

use std::io;

/// Microsoft's page on the free pack that gives Windows N and KN their encoders.
pub const MEDIA_FEATURE_PACK: &str = "https://support.microsoft.com/en-us/topic/media-feature-pack-list-for-windows-n-editions-c1c6fffa-d052-8338-7a79-a4bb980a700a";

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    /// The core maps this to `{error:{code:'MissingTool',message}}`.
    #[error("{tool} not found. The installed app has its own: install Open VFX Studio again. If you built it yourself, install ffmpeg or set OVS_{} to one you have.", .tool.to_uppercase())]
    MissingTool { tool: String },
    #[error("{bin} exited with code {code}: {stderr_tail}")]
    Failed {
        bin: String,
        code: String,
        stderr_tail: String,
    },
    #[error("aborted")]
    Cancelled,
    /// The core maps this to `{error:{code:'NoEncoder',message,url}}`.
    #[error(
        "This computer has nothing that makes H.264 video, so OVS cannot make an MP4. Windows N and KN come without it: add Microsoft's free Media Feature Pack in Settings, Optional features, then restart the computer ({MEDIA_FEATURE_PACK})."
    )]
    NoEncoder,
    #[error("encoder {0} is not an allowed H.264 encoder")]
    EncoderNotAllowed(String),
    #[error("{0}")]
    Invalid(String),
    #[error("could not parse ffprobe output: {0}")]
    Parse(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

pub type Result<T> = std::result::Result<T, MediaError>;
