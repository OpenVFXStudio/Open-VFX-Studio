//! ffmpeg/ffprobe tooling: tool lookup, probing, preview proxies, thumbnail sheets, waveforms, encoder detection.
//! Output formats match the TypeScript `@ovs/media` package exactly (the studio and core read them).

mod aside;
mod atomic;
mod beats;
mod bin;
mod channels;
mod colour;
mod encoders;
mod encoders_hevc;
pub mod fft;
mod frames;
pub mod grid;
mod hdr;
mod hwdecode;
pub mod js;
pub mod left;
mod loudness;
mod pipes;
pub mod platform;
mod probe;
mod proxy;
mod remux;
mod reverse;
mod sound_place;
mod sound_profile;
mod stall;
pub mod started;
mod stills;
mod thumbs;
pub mod track;
mod waveform;

#[cfg(windows)]
pub use aside::quiet_flags;
pub use aside::{aside, cache_of};
pub use atomic::{TempDir, remove_dir_soon, with_temp_output};
pub use beats::{Beats, find_beats};
pub use bin::{
    KEEP_FILTERS, ProgressFn, RunOpts, RunOutput, ffmpeg_path, ffprobe_path, managed_tool,
    rebuilt_filters, resolve_tool, run, shipped_tool,
};
pub use channels::{SoundShape, channels, sound_shape};
pub use colour::{
    Colours, READ, READ_AS_709, TAG_709, UNLABELLED, escape_filter_text, picture_to_709, rgb_to_709,
};
pub use encoders::{
    Encoders, H264_CANDIDATES, detect_encoders, h264_encoder, h264_for, makes_size, pick_h264,
    proxy_encoder_args, software_h264,
};
pub use encoders_hevc::{HEVC_CANDIDATES, detect_hevc, hevc_for};
pub use frames::{own_pictures, picture_times, seen_size};
pub use grid::{GridRead, grid_lead, grid_read, grid_read_held, grid_read_led, last_frame};
pub use hdr::Hdr;
pub use loudness::{
    Loudness, READ_LOUDNESS, measure_joined, measure_loudness, measure_loudness_span, read_loudness,
};
pub use pipes::{PicturesIn, PicturesOut, Pixels};
pub use probe::{
    MediaKind, PictureFacts, Probe, SQUARE_PIXELS, frame_count, picture_facts, probe, shown_size,
    sound_seconds,
};
pub use proxy::{OPUS_ARGS, ProxyOpts, alpha_decoder_args, make_proxy, processor_share, proxy_ext};
pub use remux::{final_name, remux};
pub use reverse::{ReverseOpts, reverse_range};
pub use sound_place::{KEEP_PLACE, SOUND_LEAD, sound_from, sound_starts_late};
pub use sound_profile::{NOISE_BANDS, SoundProfile, sound_profile};
pub use stall::STALL_LIMIT;
pub use stills::{Stills, read_shown, stills};

/// An ffmpeg numbered-file pattern (`frames/%05d.png`) under `dir`: a `%` in the folder's own name is written `%%`,
/// so a project folder like "100% 프로젝트" still works.
pub fn frame_pattern(dir: &std::path::Path, pattern: &str) -> std::ffi::OsString {
    let d = dir.to_string_lossy().replace('%', "%%");
    std::ffi::OsString::from(format!("{d}{}{pattern}", std::path::MAIN_SEPARATOR))
}
pub use thumbs::{SheetPlan, ThumbOpts, ThumbPlan, ThumbSheet, make_thumbs, plan_sheets};
pub use tokio_util::sync::CancellationToken;
pub use waveform::{is_old_waveform, make_waveform, mark_waveform};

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
    #[error(
        "{tool} stopped working: it used no CPU and wrote nothing for {}, so it was ended",
        said(.limit)
    )]
    Stalled {
        tool: String,
        limit: std::time::Duration,
    },
    #[error("aborted")]
    Cancelled,
    /// The core maps this to `{error:{code:'NoEncoder',message,url}}`.
    #[error(
        "This computer has nothing that makes H.264 video, so OVS cannot make an MP4. Windows N and KN come without it: add Microsoft's free Media Feature Pack in Settings, Optional features, then restart the computer ({MEDIA_FEATURE_PACK})."
    )]
    NoEncoder,
    #[error(
        "H.265 needs a graphics card that can make it, and this PC has none in use; export as h264 instead"
    )]
    NoHevcEncoder,
    #[error(
        "{width}x{height} is too small for H.265 on this PC's graphics card; export as h264 instead"
    )]
    HevcTooSmall { width: u32, height: u32 },
    #[error("encoder {0} is not an allowed H.264 encoder")]
    EncoderNotAllowed(String),
    #[error("{0}")]
    Invalid(String),
    #[error("could not parse ffprobe output: {0}")]
    Parse(String),
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// `5 minutes`, `90 seconds`.
fn said(d: &std::time::Duration) -> String {
    match d.as_secs() {
        s if s >= 60 && s % 60 == 0 => format!("{} minutes", s / 60),
        s => format!("{s} seconds"),
    }
}

pub type Result<T> = std::result::Result<T, MediaError>;
