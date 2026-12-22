//! What a render is saved as (pro editor stage 6): each format's encoder arguments, sound and file. H.264 is the
//! preset's own ([`Preset::video_args`]) and unchanged; the picture is composed the same way for every format.
use super::presets::{Preset, PresetError, Quality};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Format {
    #[default]
    H264,
    H265,
    ProRes,
    /// No sound.
    Gif,
    /// Sound only.
    Wav,
    /// Sound only.
    M4a,
}

/// A GIF's short side when none is asked for: at a video's size it is far too big to send to anyone.
pub const GIF_SHORT: u32 = 480;

/// The endings a file name may come with from another format; any other ending is part of the name.
const ENDINGS: [&str; 9] = [
    "mp4", "mov", "gif", "wav", "m4a", "mkv", "webm", "m4v", "mp3",
];

impl Format {
    pub const ALL: [Format; 6] = [
        Format::H264,
        Format::H265,
        Format::ProRes,
        Format::Gif,
        Format::Wav,
        Format::M4a,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Format::H264 => "h264",
            Format::H265 => "h265",
            Format::ProRes => "prores",
            Format::Gif => "gif",
            Format::Wav => "wav",
            Format::M4a => "m4a",
        }
    }

    /// What [`Format::id`] gives.
    pub fn parse(s: &str) -> Option<Format> {
        Self::ALL.into_iter().find(|f| f.id() == s)
    }

    pub fn ext(self) -> &'static str {
        match self {
            Format::H264 | Format::H265 => "mp4",
            Format::ProRes => "mov",
            Format::Gif => "gif",
            Format::Wav => "wav",
            Format::M4a => "m4a",
        }
    }

    pub fn has_picture(self) -> bool {
        !matches!(self, Format::Wav | Format::M4a)
    }

    pub fn has_sound(self) -> bool {
        self != Format::Gif
    }

    /// Whether the picture may have a transparent background.
    pub fn takes_alpha(self) -> bool {
        matches!(self, Format::ProRes | Format::Gif)
    }

    /// The ending of a video chunk: a GIF's are lossless, and its colours are chosen over all of them at the end.
    pub fn chunk_ext(self) -> &'static str {
        match self {
            Format::ProRes => "mov",
            Format::Gif => "mkv",
            _ => "mp4",
        }
    }

    /// `out.mp4` for a ProRes is `out.mov`: a player goes by the ending. H.264 keeps the name it is given.
    pub fn named(self, out: &std::path::Path) -> std::path::PathBuf {
        if self == Format::H264 {
            return out.to_path_buf();
        }
        let ext = out
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if ext == self.ext() {
            return out.to_path_buf();
        }
        if ENDINGS.contains(&ext.as_str()) {
            return out.with_extension(self.ext());
        }
        let mut name = out.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".{}", self.ext()));
        out.with_file_name(name)
    }
}

/// How a chunk of the picture is encoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoCode {
    pub args: Vec<String>,
    /// A filter the composed picture goes through first.
    pub filter: Option<String>,
    /// How many times longer a frame takes than an H.264 one on the graphics card, for the progress.
    pub slower: u64,
}

/// Constant quality of the H.265 encoders: Standard 23, High 19, Small 28.
fn h265_quality(q: Quality) -> &'static str {
    match q {
        Quality::Standard => "23",
        Quality::High => "19",
        Quality::Small => "28",
    }
}

fn h265(p: &Preset, enc: &str) -> Result<VideoCode, PresetError> {
    let q = h265_quality(p.quality);
    let mut filter = None;
    let mut slower = 1;
    let args: Vec<String> = match enc {
        "hevc_nvenc" => {
            format!("-preset p5 -rc vbr -cq {q} -b:v 0 -pix_fmt yuv420p")
        }
        "hevc_qsv" => format!("-global_quality {q} -pix_fmt nv12"),
        "hevc_amf" => format!("-quality quality -rc cqp -qp_i {q} -qp_p {q} -pix_fmt yuv420p"),
        "libkvazaar" => {
            slower = 20;
            // It takes only sides that are a multiple of 8: the picture is padded to one, and the stream says to show
            // the picture without the padding.
            let (w, h) = (p.width.next_multiple_of(8), p.height.next_multiple_of(8));
            let crop = if (w, h) == (p.width, p.height) {
                String::new()
            } else {
                filter = Some(format!("pad=w={w}:h={h}:x=0:y=0"));
                format!(
                    " -bsf:v hevc_metadata=crop_right={}:crop_bottom={}",
                    w - p.width,
                    h - p.height
                )
            };
            format!(
                "-kvazaar-params {},qp={q} -pix_fmt yuv420p{crop}",
                ovs_media::KVAZAAR_PARAMS
            )
        }
        _ => return Err(PresetError::EncoderNotAllowed(enc.to_string())),
    }
    .split(' ')
    .map(String::from)
    .collect();
    // `hvc1`: Apple's players take no other tag.
    let mut all = vec!["-c:v".to_string(), enc.to_string()];
    all.extend(args);
    all.extend(["-tag:v".to_string(), "hvc1".to_string()]);
    Ok(VideoCode {
        args: all,
        filter,
        slower,
    })
}

/// How `p`'s format encodes the picture; `enc` is the H.264 or H.265 encoder of this PC (the others need none).
pub fn video_code(p: &Preset, enc: &str) -> Result<VideoCode, PresetError> {
    let plain = |s: String, slower| VideoCode {
        args: s.split(' ').map(String::from).collect(),
        filter: None,
        slower,
    };
    Ok(match p.format {
        Format::H265 => h265(p, enc)?,
        Format::ProRes => {
            // 4444 is the only one that carries transparency; else LT, 422 or HQ.
            let (profile, pix) = match (p.alpha, p.quality) {
                (true, _) => (4, "yuva444p10le"),
                (_, Quality::Small) => (1, "yuv422p10le"),
                (_, Quality::Standard) => (2, "yuv422p10le"),
                (_, Quality::High) => (3, "yuv422p10le"),
            };
            plain(
                format!("-c:v prores_ks -profile:v {profile} -vendor apl0 -pix_fmt {pix}"),
                5,
            )
        }
        Format::Gif => {
            let pix = if p.alpha { "yuva420p" } else { "yuv420p" };
            plain(format!("-c:v ffv1 -level 3 -pix_fmt {pix}"), 2)
        }
        Format::H264 | Format::Wav | Format::M4a => VideoCode {
            args: p.video_args(enc)?,
            filter: None,
            slower: 1,
        },
    })
}

/// The sound's file in the work folder and its encoder arguments (H.264's as they always were).
pub fn audio_code(p: &Preset) -> (&'static str, Vec<String>) {
    let list = |a: &[&str]| a.iter().map(|s| s.to_string()).collect();
    match p.format {
        Format::ProRes | Format::Wav => (
            "audio.wav",
            list(&["-c:a", "pcm_s24le", "-ar", "48000", "-rf64", "auto"]),
        ),
        Format::M4a => {
            let rate = match p.quality {
                Quality::Small => "128k",
                Quality::Standard => "192k",
                Quality::High => "320k",
            };
            (
                "audio.m4a",
                list(&["-c:a", "aac", "-b:a", rate, "-ar", "48000"]),
            )
        }
        _ => ("audio.m4a", list(p.audio_args)),
    }
}

/// A GIF's frames a second: the video's own up to 10 (Small), 15 or 30 (High).
pub fn gif_fps(quality: Quality, fps: f64) -> f64 {
    fps.min(match quality {
        Quality::Small => 10.0,
        Quality::Standard => 15.0,
        Quality::High => 30.0,
    })
}

/// The two passes of a GIF over its joined picture: choosing one palette for all of it, then drawing with it (which
/// reads the palette as its second input).
pub fn gif_filters(p: &Preset, fps: f64) -> (String, String) {
    let rate = crate::js::js_num(gif_fps(p.quality, fps));
    let dither = match p.quality {
        // An even pattern packs far smaller than scattered dots.
        Quality::Small => "bayer:bayer_scale=4",
        _ => "sierra2_4a",
    };
    let (keep, cut) = if p.alpha {
        (":reserve_transparent=1", ":alpha_threshold=128")
    } else {
        (":reserve_transparent=0", "")
    };
    let read = format!("{},format=bgra", super::matrix::READ);
    (
        format!("fps={rate},{read},palettegen=stats_mode=full{keep}"),
        format!("[0:v]fps={rate},{read}[x];[x][1:v]paletteuse=dither={dither}{cut}"),
    )
}
