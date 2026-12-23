use crate::bin::{ffmpeg_path, os, run};
use crate::{MediaError, Result, RunOpts};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use tokio::sync::Mutex;

/// Allowed H.264 encoders, in preference order: a Mac's own (`h264_videotoolbox`; ffmpeg lists it only there, and there
/// none of the next four), the graphics card's, then Windows' own in software (`h264_mf`, Media Foundation; missing on
/// Windows N and KN until Microsoft's Media Feature Pack is added). The ffmpeg OVS ships has no `libopenh264`: that is for
/// a source build with another ffmpeg. Never libx264/libx265 (LGPL build).
pub const H264_CANDIDATES: [&str; 6] = [
    "h264_videotoolbox",
    "h264_nvenc",
    "h264_qsv",
    "h264_amf",
    "h264_mf",
    "libopenh264",
];

/// Whether an encoder needs no graphics card. (A Mac's own takes a part of the chip made for it, not the graphics cores.)
pub(crate) fn is_software(encoder: &str) -> bool {
    encoder.starts_with("lib") || encoder == "h264_mf" || encoder.ends_with("_videotoolbox")
}

/// `OVS_ENCODERS=software`: leave the graphics card alone (a driver that fails, tests).
pub(crate) fn software_only() -> bool {
    std::env::var("OVS_ENCODERS").is_ok_and(|v| v.eq_ignore_ascii_case("software"))
}

/// The candidates to try, in order: those ffmpeg lists, and only software ones when asked.
pub(crate) fn to_try<'a>(
    candidates: &[&'a str],
    listed: impl Fn(&str) -> bool,
    software: bool,
) -> Vec<&'a str> {
    candidates
        .iter()
        .copied()
        .filter(|c| listed(c) && (!software || is_software(c)))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Encoders {
    /// The preferred usable H.264 encoder, or empty when none works.
    pub h264: String,
    pub available: Vec<String>,
}

pub fn pick_h264(e: &Encoders) -> &str {
    &e.h264
}

/// The H.264 encoder of this computer, `NoEncoder` when none works.
pub async fn h264_encoder() -> Result<String> {
    match detect_encoders().await?.h264 {
        e if e.is_empty() => Err(MediaError::NoEncoder),
        e => Ok(e),
    }
}

/// From this many pixels on a side every encoder works that [`detect_encoders`] found: it tries them at this size.
const TRIED: u32 = 256;

/// An encoder and a size, and whether it makes pictures of that size.
type Sizes = HashMap<(String, u32, u32), bool>;

/// Whether `encoder` makes pictures of `width` × `height`. Encoders refuse very small ones (NVIDIA's by the card, Windows'
/// own from 32 pixels down), so a small one is tried, once for each size.
pub async fn makes_size(encoder: &str, width: u32, height: u32) -> bool {
    static KNOWN: Mutex<Option<Sizes>> = Mutex::const_new(None);
    if width.min(height) >= TRIED {
        return true;
    }
    // Encoders take even sides.
    let (w, h) = (
        width.max(1).next_multiple_of(2),
        height.max(1).next_multiple_of(2),
    );
    let mut known = KNOWN.lock().await;
    let known = known.get_or_insert_default();
    let key = (encoder.to_string(), w, h);
    if let Some(k) = known.get(&key) {
        return *k;
    }
    let Ok(ffmpeg) = ffmpeg_path() else {
        return true;
    };
    let makes = makes_one(&ffmpeg, encoder, w, h).await;
    known.insert(key, makes);
    makes
}

/// The H.264 encoder for pictures of `width` × `height`: this computer's ([`h264_encoder`]), or for a very small picture
/// the next one that makes it (when none does, this computer's, which then says so).
pub async fn h264_for(width: u32, height: u32) -> Result<String> {
    let found = detect_encoders().await?;
    for e in &found.available {
        if makes_size(e, width, height).await {
            return Ok(e.clone());
        }
    }
    h264_encoder().await
}

static CACHE: Mutex<Option<Encoders>> = Mutex::const_new(None);

/// The H.264 encoder that leaves the graphics card alone; `None` when this computer has none that works.
pub async fn software_h264() -> Option<String> {
    let e = detect_encoders().await.ok()?;
    e.available.into_iter().find(|c| is_software(c))
}

/// Cached after the first success; a failed detection (ffmpeg missing or broken) is not cached.
pub async fn detect_encoders() -> Result<Encoders> {
    cached_detect(&CACHE, detect).await
}

pub(crate) async fn cached_detect<F, Fut>(cache: &Mutex<Option<Encoders>>, f: F) -> Result<Encoders>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<Encoders>>,
{
    let mut guard = cache.lock().await;
    if let Some(e) = guard.as_ref() {
        return Ok(e.clone());
    }
    let e = f().await?;
    *guard = Some(e.clone());
    Ok(e)
}

/// Encoder name from one `ffmpeg -encoders` line: `^\s*[VAS][\w.]{5}\s+(\S+)`.
fn encoder_name(line: &str) -> Option<&str> {
    let l = line.trim_start();
    let mut it = l.char_indices();
    let (_, first) = it.next()?;
    if !matches!(first, 'V' | 'A' | 'S') {
        return None;
    }
    let mut end = first.len_utf8();
    for _ in 0..5 {
        let (i, c) = it.next()?;
        if !(c.is_alphanumeric() || c == '_' || c == '.') {
            return None;
        }
        end = i + c.len_utf8();
    }
    let rest = &l[end..];
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    rest.split_whitespace().next()
}

/// The encoders ffmpeg lists.
pub(crate) async fn listed_encoders(ffmpeg: &std::path::Path) -> Result<HashSet<String>> {
    let out = run(
        ffmpeg,
        &[os("-hide_banner"), os("-encoders")],
        RunOpts::default(),
    )
    .await?;
    Ok(out
        .stdout
        .lines()
        .filter_map(encoder_name)
        .map(String::from)
        .collect())
}

/// Whether `encoder` makes one frame of this size here (listed but not usable: no graphics card, no driver).
async fn makes_one(ffmpeg: &std::path::Path, encoder: &str, width: u32, height: u32) -> bool {
    let picture = format!("color=c=black:s={width}x{height}:r=30:d=0.2");
    let args = [
        "-hide_banner",
        "-f",
        "lavfi",
        "-i",
        &picture,
        "-frames:v",
        "1",
        "-c:v",
        encoder,
        "-f",
        "null",
        "-",
    ]
    .map(os);
    run(ffmpeg, &args, RunOpts::default()).await.is_ok()
}

async fn detect() -> Result<Encoders> {
    let ffmpeg = ffmpeg_path()?;
    let listed = listed_encoders(&ffmpeg).await?;
    let mut available = Vec::new();
    for enc in to_try(&H264_CANDIDATES, |c| listed.contains(c), software_only()) {
        if makes_one(&ffmpeg, enc, TRIED, TRIED).await {
            available.push(enc.to_string());
        }
    }
    Ok(Encoders {
        h264: available.first().cloned().unwrap_or_default(),
        available,
    })
}

/// The bit rate of a `width` × `height` proxy from an encoder without a constant quality: 2 Mbit/s at 960×540, as much
/// for each pixel at other sizes (at 1080p, 2 Mbit/s of `h264_mf` is a blur), never less.
fn proxy_bitrate(width: u32, height: u32) -> String {
    let pixels = u64::from(width) * u64::from(height);
    let kbit = pixels * 2000 / (960 * 540);
    format!("{}k", kbit.clamp(2000, 32_000))
}

/// Encoder-specific quality args for a preview proxy of `width` × `height`.
pub fn proxy_encoder_args(enc: &str, width: u32, height: u32) -> Result<Vec<String>> {
    let bitrate = proxy_bitrate(width, height);
    let a: &[&str] = match enc {
        "h264_nvenc" => &["-preset", "p4", "-rc", "vbr", "-cq", "28", "-b:v", "0"],
        "h264_qsv" => &["-global_quality", "28"],
        "h264_amf" => &[
            "-quality", "balanced", "-rc", "cqp", "-qp_i", "28", "-qp_p", "28",
        ],
        // Bit rates: the quality mode of `h264_mf` gives sizes nobody can foresee; a Mac's shifts soft colours in small
        // pictures under 75, and matching colours measures them in a proxy.
        "h264_mf" | "libopenh264" | "h264_videotoolbox" => &["-b:v", &bitrate],
        _ => return Err(MediaError::EncoderNotAllowed(enc.to_string())),
    };
    Ok(["-c:v", enc]
        .iter()
        .chain(a)
        .map(|s| s.to_string())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_encoder_lines() {
        assert_eq!(
            encoder_name(" V....D libopenh264          OpenH264 H.264"),
            Some("libopenh264")
        );
        assert_eq!(
            encoder_name(" V....D h264_nvenc           NVIDIA"),
            Some("h264_nvenc")
        );
        assert_eq!(
            encoder_name(" A....D aac                  AAC"),
            Some("aac")
        );
        assert_eq!(encoder_name(" ------"), None);
        assert_eq!(encoder_name("Encoders:"), None);
    }

    #[test]
    fn pick_order_and_args_never_libx264() {
        assert!(proxy_encoder_args("libx264", 960, 540).is_err());
        assert!(proxy_encoder_args("libx265", 960, 540).is_err());
        assert_eq!(
            proxy_encoder_args("h264_mf", 960, 540).unwrap(),
            ["-c:v", "h264_mf", "-b:v", "2000k"]
        );
        assert_eq!(
            H264_CANDIDATES.as_slice(),
            [
                "h264_videotoolbox",
                "h264_nvenc",
                "h264_qsv",
                "h264_amf",
                "h264_mf",
                "libopenh264"
            ]
        );
        let e = Encoders {
            h264: "h264_mf".into(),
            available: vec!["h264_mf".into()],
        };
        assert_eq!(pick_h264(&e), "h264_mf");
    }

    /// The bit rate follows the picture: the same for each pixel, upright or not, and never under 2 Mbit/s.
    #[test]
    fn a_software_proxy_gets_a_bit_rate_for_its_size() {
        let rate = |w, h| proxy_encoder_args("h264_mf", w, h).unwrap().pop().unwrap();
        assert_eq!(rate(1920, 1080), "8000k");
        assert_eq!(rate(1080, 1920), "8000k");
        assert_eq!(rate(3840, 2160), "32000k");
        assert_eq!(rate(320, 180), "2000k");
        // The cards keep their constant quality.
        let nv = |w, h| proxy_encoder_args("h264_nvenc", w, h).unwrap();
        assert_eq!(nv(320, 180), nv(3840, 2160));
    }

    /// `OVS_ENCODERS=software` keeps Windows' own encoder.
    #[test]
    fn software_only_leaves_the_cards_out() {
        // (A Windows ffmpeg lists no VideoToolbox.)
        let ours = |c: &str| !["libopenh264", "h264_qsv", "h264_videotoolbox"].contains(&c);
        assert_eq!(
            to_try(&H264_CANDIDATES, ours, false),
            ["h264_nvenc", "h264_amf", "h264_mf"]
        );
        assert_eq!(to_try(&H264_CANDIDATES, ours, true), ["h264_mf"]);
        assert_eq!(
            to_try(&H264_CANDIDATES, |_| true, true),
            ["h264_videotoolbox", "h264_mf", "libopenh264"]
        );
    }

    /// A Mac has one encoder, the system's own: it is no graphics card's, so it is there with those left alone too. Its
    /// proxies are as big as Windows' own encoder's.
    #[test]
    fn a_mac_has_the_systems_own_encoder() {
        let mac = |c: &str| c.ends_with("_videotoolbox");
        for software in [false, true] {
            assert_eq!(
                to_try(&H264_CANDIDATES, mac, software),
                ["h264_videotoolbox"]
            );
        }
        for (w, h, rate) in [(960, 540, "2000k"), (1920, 1080, "8000k")] {
            assert_eq!(
                proxy_encoder_args("h264_videotoolbox", w, h).unwrap(),
                ["-c:v", "h264_videotoolbox", "-b:v", rate]
            );
        }
    }

    #[tokio::test]
    async fn retries_after_a_failed_detection_instead_of_caching_the_failure() {
        let cache = Mutex::new(None);
        let miss = || async {
            Err::<Encoders, _>(MediaError::MissingTool {
                tool: "ffmpeg".into(),
            })
        };
        assert!(cached_detect(&cache, miss).await.is_err());
        assert!(cache.lock().await.is_none());
        let ok = cached_detect(&cache, || async {
            Ok(Encoders {
                h264: "x".into(),
                available: vec!["x".into()],
            })
        })
        .await
        .unwrap();
        assert_eq!(ok.h264, "x");
        // now cached: the closure must not run
        let again = cached_detect(&cache, miss).await.unwrap();
        assert_eq!(again, ok);
    }
}
