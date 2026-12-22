//! Export presets and loudness arguments. Port of `packages/render/src/compose/presets.ts`.
use super::formats::Format;
use crate::js::js_num;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PresetError {
    #[error("encoder {} is not an allowed H.264 encoder", if .0.is_empty() { "(none)" } else { .0 })]
    EncoderNotAllowed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preset {
    pub id: &'static str,
    pub width: u32,
    pub height: u32,
    pub audio_args: &'static [&'static str],
    pub quality: Quality,
    /// What it is saved as.
    pub format: Format,
    /// The background stays transparent (formats that take it).
    pub alpha: bool,
}

/// The encoder's constant quality (spec 2026-12-12-render-dialog): Standard 19, High 15 (bigger file), Small 25.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Quality {
    #[default]
    Standard,
    High,
    Small,
}

impl Quality {
    /// `standard`, `high`, `small`.
    pub fn parse(s: &str) -> Option<Quality> {
        match s {
            "standard" => Some(Quality::Standard),
            "high" => Some(Quality::High),
            "small" => Some(Quality::Small),
            _ => None,
        }
    }
    /// What [`Quality::parse`] reads back.
    pub fn id(self) -> &'static str {
        match self {
            Quality::Standard => "standard",
            Quality::High => "high",
            Quality::Small => "small",
        }
    }
    fn cq(self) -> &'static str {
        match self {
            Quality::Standard => "19",
            Quality::High => "15",
            Quality::Small => "25",
        }
    }
    /// Mbit/s up to 1080p, for the encoders in software: none has a constant quality that can be relied on.
    fn bitrate(self) -> u64 {
        match self {
            Quality::Standard => 16,
            Quality::High => 24,
            Quality::Small => 8,
        }
    }
}

/// `base` with `short` as its short side (`None`: its own size; 1440 is 2560×1440, or 1440×2560 for a vertical
/// project) in the project's shape (`project_width` × `project_height`; both sides even), at `quality`.
pub fn sized(
    base: &Preset,
    short: Option<u32>,
    project_width: u32,
    project_height: u32,
    quality: Quality,
) -> Preset {
    let mut p = *base;
    p.quality = quality;
    let short = short.or((p.format == Format::Gif).then_some(super::formats::GIF_SHORT));
    if let Some(s) = short {
        let (pw, ph) = (
            f64::from(project_width.max(1)),
            f64::from(project_height.max(1)),
        );
        // The long side of `s` as asked, so the project's own short side gives the project's own size.
        let long = (f64::from(s) * pw.max(ph) / pw.min(ph)).round() as u32;
        let (s, long) = (s.max(2).next_multiple_of(2), long.next_multiple_of(2));
        (p.width, p.height) = if ph > pw { (s, long) } else { (long, s) };
    }
    p
}

/// `base` saved as `format`, its background transparent when `alpha` and the format takes it.
pub fn saved_as(base: &Preset, format: Format, alpha: bool) -> Preset {
    Preset {
        format,
        alpha: alpha && format.takes_alpha(),
        ..*base
    }
}

const AUDIO_ARGS: &[&str] = &["-c:a", "aac", "-b:a", "320k", "-ar", "48000"];

pub const PRESETS: [Preset; 4] = [
    Preset {
        id: "youtube",
        width: 1920,
        height: 1080,
        audio_args: AUDIO_ARGS,
        quality: Quality::Standard,
        format: Format::H264,
        alpha: false,
    },
    Preset {
        id: "shorts",
        width: 1080,
        height: 1920,
        audio_args: AUDIO_ARGS,
        quality: Quality::Standard,
        format: Format::H264,
        alpha: false,
    },
    // Instagram's feed shows at most 4:5 without cutting it.
    Preset {
        id: "instagram",
        width: 1080,
        height: 1350,
        audio_args: AUDIO_ARGS,
        quality: Quality::Standard,
        format: Format::H264,
        alpha: false,
    },
    Preset {
        id: "preview",
        width: 960,
        height: 540,
        audio_args: AUDIO_ARGS,
        quality: Quality::Standard,
        format: Format::H264,
        alpha: false,
    },
];

/// Looks a preset up by id (`youtube`, `shorts`, `instagram`, `preview`).
pub fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

impl Preset {
    /// Encoder arguments; only the allowed H.264 encoders (never `libx264`/`libx265`).
    pub fn video_args(&self, enc: &str) -> Result<Vec<String>, PresetError> {
        let q = self.quality.cq();
        // A bigger picture gets as much for each pixel (2160p: four times as much).
        let pixels = u64::from(self.width) * u64::from(self.height);
        let b = self.quality.bitrate() * 1000 * pixels.max(1920 * 1080) / (1920 * 1080);
        let b = format!("{b}k");
        let args: Vec<&str> = match enc {
            "h264_nvenc" => vec![
                "-preset", "p5", "-rc", "vbr", "-cq", q, "-b:v", "0", "-pix_fmt", "yuv420p",
            ],
            "h264_qsv" => vec!["-global_quality", q, "-pix_fmt", "nv12"],
            "h264_amf" => vec![
                "-quality", "quality", "-rc", "cqp", "-qp_i", q, "-qp_p", q, "-pix_fmt", "yuv420p",
            ],
            // 60: a keyframe every one or two seconds; Windows' encoder would make one for a whole chunk.
            "h264_mf" | "libopenh264" => vec!["-b:v", &b, "-g", "60", "-pix_fmt", "yuv420p"],
            _ => return Err(PresetError::EncoderNotAllowed(enc.to_string())),
        };
        let mut v = vec!["-c:v".to_string(), enc.to_string()];
        v.extend(args.iter().map(|s| s.to_string()));
        Ok(v)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoudnessMeasured {
    pub i: f64,
    pub tp: f64,
    pub lra: f64,
    pub thresh: f64,
    pub offset: f64,
}

/// Single-pass loudnorm, or two-pass (linear) when measurements from a first pass are given.
pub fn loudness_args(measured: Option<&LoudnessMeasured>) -> String {
    loudness_args_at(ovs_project::sound::LOUDNESS_FIRST, measured)
}

/// [`loudness_args`] for a loudness of `lufs` (within what loudnorm takes).
pub fn loudness_args_at(lufs: f64, measured: Option<&LoudnessMeasured>) -> String {
    let base = format!(
        "loudnorm=I={}:TP=-1:LRA=11",
        js_num(lufs.clamp(-70.0, -5.0))
    );
    match measured {
        None => base,
        Some(m) => format!(
            "{base}:measured_I={}:measured_TP={}:measured_LRA={}:measured_thresh={}:offset={}:linear=true",
            js_num(m.i),
            js_num(m.tp),
            js_num(m.lra),
            js_num(m.thresh),
            js_num(m.offset)
        ),
    }
}
