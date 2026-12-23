use crate::bin::{ffprobe_path, os, run};
use crate::{Colours, Hdr, MediaError, Result, RunOpts};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    Video,
    Audio,
    Image,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    pub kind: MediaKind,
    pub duration_sec: f64,
    pub fps: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub has_audio: bool,
    pub vfr: bool,
    /// Its pictures may come unevenly, a second or more apart: `vfr`, or a format whose header does not say (what a
    /// screen recorder writes while the screen stands still).
    #[serde(skip)]
    pub sparse: bool,
    /// Where the video ends, in seconds of the file: before the file's end when its sound goes on longer. `None` when
    /// the file does not say (what a browser records) or is no video.
    #[serde(skip)]
    pub pictures_end: Option<f64>,
    /// The picture carries transparency (an alpha pixel format, or VP9 with an alpha side channel).
    pub alpha: bool,
    /// The picture is stored turned and plays rotated (a display matrix, or the `rotate` tag phones write).
    #[serde(skip)]
    pub rotated: bool,
    /// It plays on its other side: `rotated` by a quarter turn, so it is shown `height` wide and `width` high.
    #[serde(skip)]
    pub turned: bool,
    /// How many times wider than high a pixel is shown, of the picture as stored: 1 for nearly all; HDV has 4/3.
    #[serde(skip)]
    pub pixel_shape: f64,
    /// HD YUV without a colour tag (and without transparency): BT.709 by its size, which nothing in the file says
    /// ([`is_untagged_hd`]).
    #[serde(skip)]
    pub untagged_hd: bool,
    /// The file says that its picture is BT.709 in limited range, whole (matrix, primaries and transfer).
    #[serde(skip)]
    pub says_709: bool,
    /// Its YUV values are BT.709 in limited range, as it says or by its size ([`Self::untagged_hd`]).
    #[serde(skip)]
    pub holds_709: bool,
    /// A video that says it is HDR in BT.2020 ([`hdr_of`]).
    #[serde(skip)]
    pub hdr: Option<Hdr>,
}

impl Probe {
    /// The width and height the picture is shown at: its sides swapped when it is stored turned (what a phone held
    /// upright records), and made wider or higher when its pixels are not square, as [`SQUARE_PIXELS`] makes it.
    /// `width` and `height` are the stored ones.
    pub fn shown(&self) -> Option<(u32, u32)> {
        let (w, h) = (self.width?, self.height?);
        let (w, h) = if self.pixel_shape == 1.0 {
            (w, h)
        } else {
            let even = |v: f64| (v / 2.0 + 0.5) as u32 * 2;
            (
                even(f64::from(w) * self.pixel_shape.max(1.0)),
                even(f64::from(h) / self.pixel_shape.min(1.0)),
            )
        };
        Some(if self.turned { (h, w) } else { (w, h) })
    }

    /// The width and height of its frames as a program that decodes it gets them: turned, whatever shape its pixels have.
    pub fn decoded(&self) -> Option<(u32, u32)> {
        let (w, h) = (self.width?, self.height?);
        Some(if self.turned { (h, w) } else { (w, h) })
    }

    /// How its colours are read.
    pub fn colours(&self) -> Colours {
        match self.hdr {
            Some(h) => Colours::Hdr(h),
            None if self.untagged_hd => Colours::Plain709,
            None => Colours::Said,
        }
    }
}

const IMAGE_CODECS: [&str; 8] = [
    "png", "mjpeg", "bmp", "webp", "gif", "tiff", "jpeg2000", "ppm",
];

fn rate(s: Option<&str>) -> Option<f64> {
    let (n, d) = s?.split_once('/')?;
    let (n, d): (f64, f64) = (n.parse().ok()?, d.parse().ok()?);
    if n == 0.0 || d == 0.0 {
        None
    } else {
        Some(n / d)
    }
}

fn num_str(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// Makes a picture whose pixels are not square one of square pixels: wider or higher, never smaller, to even sides
/// ([`Probe::shown`]).
pub const SQUARE_PIXELS: &str = "scale=w=trunc(iw*max(sar\\,1)/2+0.5)*2:h=trunc(ih/min(sar\\,1)/2+0.5)*2:flags=bicubic+accurate_rnd+full_chroma_int,setsar=1";

/// The shape a stream says its pixels have (`4:3`); 1 when it says none, or one nobody can see.
fn pixel_shape(v: &Value) -> f64 {
    let said = v["sample_aspect_ratio"].as_str().unwrap_or_default();
    let shape = rate(Some(&said.replace(':', "/"))).unwrap_or(1.0);
    if (0.1..=10.0).contains(&shape) && (shape - 1.0).abs() >= 0.01 {
        shape
    } else {
        1.0
    }
}

const PROBE_ARGS: [&str; 6] = [
    "-v",
    "error",
    "-print_format",
    "json",
    "-show_format",
    "-show_streams",
];

pub async fn probe(file: &Path) -> Result<Probe> {
    let mut args: Vec<OsString> = PROBE_ARGS.map(os).into();
    args.push(file.as_os_str().to_owned());
    let out = run(&ffprobe_path()?, &args, RunOpts::default()).await?;
    parse_probe(&out.stdout)
}

/// The size the picture of the video `file` is shown at ([`Probe::shown`]); `None` when it cannot be read. The project
/// keeps the stored size of a file, so whoever measures on the picture asks here ([`picture_facts`]).
pub fn shown_size(file: &Path) -> Option<(u32, u32)> {
    picture_facts(file).map(|s| s.shown)
}

/// What is asked of a video's picture again and again: [`Probe::shown`], [`Probe::decoded`], [`Probe::sparse`] and
/// [`Probe::pictures_end`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PictureFacts {
    pub shown: (u32, u32),
    pub decoded: (u32, u32),
    /// [`Probe::sparse`].
    pub sparse: bool,
    /// [`Probe::pictures_end`].
    pub pictures_end: Option<f64>,
}

/// The facts of the video `file`. Waits for ffprobe the first time (a few hundredths of a second); the answer is kept
/// while the file stays as it is.
pub fn picture_facts(file: &Path) -> Option<PictureFacts> {
    type Known = HashMap<(PathBuf, u64, Option<SystemTime>), Option<PictureFacts>>;
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let known = || KNOWN.lock().unwrap_or_else(|p| p.into_inner());
    let m = std::fs::metadata(file).ok()?;
    let key = (file.to_path_buf(), m.len(), m.modified().ok());
    if let Some(sizes) = known().as_ref().and_then(|k| k.get(&key).copied()) {
        return sizes;
    }
    let mut c = std::process::Command::new(ffprobe_path().ok()?);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(
        &mut c,
        crate::platform::CREATE_NO_WINDOW,
    );
    let out = c.args(PROBE_ARGS).arg(file).stdin(Stdio::null()).output();
    let said = String::from_utf8_lossy(&out.ok()?.stdout).into_owned();
    let sizes = parse_probe(&said).ok().and_then(|p| {
        Some(PictureFacts {
            shown: p.shown()?,
            decoded: p.decoded()?,
            sparse: p.sparse,
            pictures_end: p.pictures_end,
        })
    });
    known().get_or_insert_default().insert(key, sizes);
    sizes
}

/// How many pictures the video of `file` holds: as its header says (.mov, .mp4), else its packets counted.
pub async fn frame_count(file: &Path) -> Result<u64> {
    let mut said = String::new();
    for (count, field) in [
        (None, "stream=nb_frames"),
        (Some("-count_packets"), "stream=nb_read_packets"),
    ] {
        let mut args: Vec<OsString> = ["-v", "error", "-select_streams", "v:0"].map(os).into();
        args.extend(count.map(os));
        args.extend(["-show_entries", field, "-of", "default=nk=1:nw=1"].map(os));
        args.push(file.as_os_str().to_owned());
        let out = run(&ffprobe_path()?, &args, RunOpts::default()).await?;
        said = out.stdout.trim().to_string();
        if let Ok(n) = said.parse() {
            return Ok(n);
        }
    }
    Err(MediaError::Parse(format!(
        "no frame count in {}: {said:?}",
        file.display()
    )))
}

/// How long the first sound of `file` is, in seconds, as its header says; `None` when the format does not say it for
/// each stream (.mkv).
pub async fn sound_seconds(file: &Path) -> Result<Option<f64>> {
    let mut args: Vec<OsString> = [
        "-v",
        "error",
        "-select_streams",
        "a:0",
        "-show_entries",
        "stream=duration",
        "-of",
        "default=nk=1:nw=1",
    ]
    .map(os)
    .into();
    args.push(file.as_os_str().to_owned());
    let out = run(&ffprobe_path()?, &args, RunOpts::default()).await?;
    Ok(out.stdout.trim().parse().ok())
}

pub(crate) fn parse_probe(json: &str) -> Result<Probe> {
    let info: Value = serde_json::from_str(json).map_err(|e| MediaError::Parse(e.to_string()))?;
    let streams: Vec<&Value> = info["streams"]
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let codec_type = |s: &Value| s["codec_type"].as_str().map(str::to_owned);
    let has_audio = streams
        .iter()
        .any(|s| codec_type(s).as_deref() == Some("audio"));
    // A song's cover art is a video stream of one picture, marked so: the file is a sound all the same.
    let is_cover = |s: &Value| has_audio && s["disposition"]["attached_pic"] == 1;
    let v = streams
        .iter()
        .find(|s| codec_type(s).as_deref() == Some("video") && !is_cover(s))
        .copied();
    let fmt = &info["format"];
    // `format.duration ?? stream.duration ?? 0`, NaN -> 0
    let duration = num_str(fmt.get("duration"))
        .or_else(|| v.and_then(|v| num_str(v.get("duration"))))
        .filter(|d| d.is_finite())
        .unwrap_or(0.0);
    let Some(v) = v else {
        return Ok(Probe {
            kind: MediaKind::Audio,
            duration_sec: duration,
            fps: None,
            width: None,
            height: None,
            has_audio,
            vfr: false,
            sparse: false,
            pictures_end: None,
            alpha: false,
            rotated: false,
            turned: false,
            pixel_shape: 1.0,
            untagged_hd: false,
            says_709: false,
            holds_709: false,
            hdr: None,
        });
    };
    let format_name = fmt["format_name"].as_str().unwrap_or("");
    let codec = v["codec_name"].as_str().unwrap_or("");
    let is_image = ["image2", "_pipe", "png_pipe", "webp_pipe"]
        .iter()
        .any(|k| format_name.contains(k))
        || (IMAGE_CODECS.contains(&codec) && !has_audio && duration == 0.0);
    let r = rate(v["r_frame_rate"].as_str());
    let avg = rate(v["avg_frame_rate"].as_str());
    let vfr = !is_image && matches!((r, avg), (Some(r), Some(a)) if (r - a).abs() / r > 0.005);
    let dim = |k: &str| v[k].as_u64().map(|n| n as u32);
    let untagged_hd = !is_image && is_untagged_hd(v);
    Ok(Probe {
        kind: if is_image {
            MediaKind::Image
        } else {
            MediaKind::Video
        },
        duration_sec: if is_image { 0.0 } else { duration },
        // Nominal rate for CFR sources; a VFR file's average is what plays back.
        fps: if is_image {
            None
        } else if vfr {
            avg
        } else {
            r
        },
        width: dim("width"),
        height: dim("height"),
        has_audio,
        vfr,
        sparse: !is_image && (vfr || format_name.contains("matroska") || format_name == "gif"),
        pictures_end: (!is_image).then(|| pictures_end(v, fmt)).flatten(),
        alpha: has_alpha(v),
        rotated: rotations(v).any(|deg| deg.rem_euclid(360.0) != 0.0),
        turned: rotations(v).any(|deg| (deg.rem_euclid(180.0) - 90.0).abs() < 1.0),
        // A photo's says how it is printed.
        pixel_shape: if is_image { 1.0 } else { pixel_shape(v) },
        untagged_hd,
        says_709: says_709(v),
        holds_709: !is_full_range(v) && (untagged_hd || v["color_space"] == "bt709"),
        hdr: if is_image { None } else { hdr_of(v) },
    })
}

/// Where video stream `v` ends: its own start and length, or the end Matroska keeps in a tag (`00:00:02.023000000`).
fn pictures_end(v: &Value, fmt: &Value) -> Option<f64> {
    let start = |v: &Value| num_str(v.get("start_time")).unwrap_or(0.0);
    let end = match num_str(v.get("duration")) {
        Some(d) => start(v) + d,
        None => {
            let tags = v["tags"].as_object()?;
            let (_, t) = tags
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("duration"))?;
            t.as_str()?.split(':').try_fold(0.0, |sum, part| {
                part.trim().parse::<f64>().ok().map(|n| sum * 60.0 + n)
            })?
        }
    };
    let end = end - start(fmt);
    (end.is_finite() && end > 0.0).then_some(end)
}

/// The HDR signal a picture says it holds: HLG or PQ with BT.2020's matrix, and no other primaries than BT.2020's. One that
/// leaves any of it out is not guessed at.
fn hdr_of(v: &Value) -> Option<Hdr> {
    let said = |k: &str| v[k].as_str().unwrap_or("unknown");
    let wide = said("color_space").starts_with("bt2020")
        && matches!(said("color_primaries"), "bt2020" | "unknown");
    match said("color_transfer") {
        "arib-std-b67" if wide => Some(Hdr::Hlg),
        "smpte2084" if wide => Some(Hdr::Pq),
        _ => None,
    }
}

/// A picture that names BT.709 for everything and is not in full range: what a browser shows as the render does.
fn says_709(v: &Value) -> bool {
    let is = |k: &str| v[k].as_str() == Some("bt709");
    is("color_space") && is("color_primaries") && is("color_transfer") && !is_full_range(v)
}

fn is_full_range(v: &Value) -> bool {
    v["color_range"] == "pc" || v["pix_fmt"].as_str().is_some_and(|f| f.starts_with("yuvj"))
}

/// A YUV picture 1280 wide or 720 high and up that names no colour matrix. Players and browsers take one for BT.709
/// (a smaller one for BT.601); ffmpeg takes every untagged picture for BT.601. Transparent ones are left out: OVS's
/// own come from RGB through ffmpeg's default, so BT.601 is right for them.
fn is_untagged_hd(v: &Value) -> bool {
    let said = v["color_space"].as_str().unwrap_or("unknown");
    let hd = v["width"].as_u64().unwrap_or(0) >= 1280 || v["height"].as_u64().unwrap_or(0) >= 720;
    let fmt = v["pix_fmt"].as_str().unwrap_or("");
    let yuv = fmt.starts_with("yuv") || fmt.starts_with("nv") || fmt.starts_with("p0");
    hd && yuv && !has_alpha(v) && matches!(said, "unknown" | "unspecified" | "reserved")
}

/// The rotations, in degrees, in the stream's display matrix (ffprobe's `side_data_list`) and in its `rotate` tag.
fn rotations(v: &Value) -> impl Iterator<Item = f64> {
    let side = v["side_data_list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| num_str(d.get("rotation")));
    let tag = v["tags"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.eq_ignore_ascii_case("rotate"))
        .filter_map(|(_, t)| num_str(Some(t)));
    side.chain(tag)
}

/// FFmpeg reports VP9 alpha as a tag (its decoder gives yuv420p); other codecs show it in the pixel format.
fn has_alpha(v: &Value) -> bool {
    let tag = v["tags"].as_object().is_some_and(|t| {
        t.iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("alpha_mode") && v == "1")
    });
    let fmt = v["pix_fmt"].as_str().unwrap_or("");
    tag || fmt.starts_with("yuva")
        || fmt.starts_with("rgba")
        || fmt.starts_with("bgra")
        || fmt.starts_with("argb")
        || fmt.starts_with("abgr")
        || fmt.starts_with("gbrap")
        || fmt.starts_with("ya")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cfr_video_and_image_and_audio() {
        let v = parse_probe(r#"{"streams":[{"codec_type":"video","codec_name":"mpeg4","r_frame_rate":"30/1","avg_frame_rate":"30/1","width":1280,"height":720},{"codec_type":"audio"}],"format":{"duration":"5.0","format_name":"mov,mp4"}}"#).unwrap();
        assert_eq!(
            (v.kind, v.fps, v.width, v.has_audio, v.vfr),
            (MediaKind::Video, Some(30.0), Some(1280), true, false)
        );
        let i = parse_probe(r#"{"streams":[{"codec_type":"video","codec_name":"png","r_frame_rate":"25/1","avg_frame_rate":"0/0","width":4,"height":4}],"format":{"format_name":"png_pipe"}}"#).unwrap();
        assert_eq!(
            (i.kind, i.duration_sec, i.fps),
            (MediaKind::Image, 0.0, None)
        );
        // As ffprobe says it of an .mp3 and an .m4a with cover art; a film with a poster is a film.
        let cover = r#"{"codec_type":"video","codec_name":"mjpeg","r_frame_rate":"90000/1","avg_frame_rate":"0/0","width":600,"height":600,"disposition":{"attached_pic":1}}"#;
        let song = parse_probe(&format!(r#"{{"streams":[{{"codec_type":"audio"}},{cover}],"format":{{"duration":"183.2","format_name":"mp3"}}}}"#)).unwrap();
        assert_eq!(song.kind, MediaKind::Audio);
        assert!(song.has_audio);
        assert_eq!(
            (song.fps, song.width, song.duration_sec),
            (None, None, 183.2)
        );
        let film = parse_probe(&format!(r#"{{"streams":[{cover},{{"codec_type":"video","codec_name":"h264","r_frame_rate":"24/1","avg_frame_rate":"24/1","width":1920,"height":1080,"disposition":{{"attached_pic":0}}}},{{"codec_type":"audio"}}],"format":{{"duration":"5"}}}}"#)).unwrap();
        assert_eq!(
            (film.kind, film.width, film.fps),
            (MediaKind::Video, Some(1920), Some(24.0))
        );
        let a = parse_probe(r#"{"streams":[{"codec_type":"audio"}],"format":{"duration":"3.0"}}"#)
            .unwrap();
        assert_eq!(
            (a.kind, a.duration_sec, a.width),
            (MediaKind::Audio, 3.0, None)
        );
    }

    #[test]
    fn the_pictures_can_end_before_the_sound() {
        let of = |video: &str, format: &str| {
            parse_probe(&format!(
                r#"{{"streams":[{{"codec_type":"video","codec_name":"h264",{video}}},{{"codec_type":"audio"}}],"format":{format}}}"#
            ))
            .unwrap()
            .pictures_end
        };
        let mp4 = r#"{"start_time":"0.5","duration":"4"}"#;
        assert_eq!(of(r#""start_time":"0.5","duration":"2""#, mp4), Some(2.0));
        // Matroska: the tag is the end on the file's clock.
        let mkv = r#"{"start_time":"0.000000","duration":"4.023000"}"#;
        let tag = r#""start_time":"0.023000","tags":{"DURATION":"00:01:02.500000000"}"#;
        assert_eq!(of(tag, mkv), Some(62.5));
        assert_eq!(of(r#""tags":{"language":"eng"}"#, mkv), None);
    }

    #[test]
    fn reads_alpha_from_pixel_format_or_the_vp9_tag() {
        let vp9 = parse_probe(r#"{"streams":[{"codec_type":"video","codec_name":"vp9","pix_fmt":"yuv420p","r_frame_rate":"30/1","avg_frame_rate":"30/1","width":2,"height":2,"tags":{"ALPHA_MODE":"1"}}],"format":{"duration":"1","format_name":"matroska,webm"}}"#).unwrap();
        let png = parse_probe(r#"{"streams":[{"codec_type":"video","codec_name":"png","pix_fmt":"rgba","width":4,"height":4}],"format":{"format_name":"png_pipe"}}"#).unwrap();
        let mp4 = parse_probe(r#"{"streams":[{"codec_type":"video","codec_name":"h264","pix_fmt":"yuv420p","r_frame_rate":"30/1","avg_frame_rate":"30/1","width":2,"height":2}],"format":{"duration":"1"}}"#).unwrap();
        assert_eq!((vp9.alpha, png.alpha, mp4.alpha), (true, true, false));
    }

    #[test]
    fn reads_rotation_from_the_display_matrix_or_the_rotate_tag() {
        let side = parse_probe(r#"{"streams":[{"codec_type":"video","codec_name":"h264","r_frame_rate":"30/1","avg_frame_rate":"30/1","width":2,"height":2,"side_data_list":[{"side_data_type":"Display Matrix","rotation":-90}]}],"format":{"duration":"1"}}"#).unwrap();
        let tag = parse_probe(r#"{"streams":[{"codec_type":"video","codec_name":"h264","r_frame_rate":"30/1","avg_frame_rate":"30/1","width":2,"height":2,"tags":{"rotate":"180"}}],"format":{"duration":"1"}}"#).unwrap();
        let upright = parse_probe(r#"{"streams":[{"codec_type":"video","codec_name":"h264","r_frame_rate":"30/1","avg_frame_rate":"30/1","width":2,"height":2,"side_data_list":[{"side_data_type":"Display Matrix","rotation":0}]}],"format":{"duration":"1"}}"#).unwrap();
        assert_eq!(
            (side.rotated, tag.rotated, upright.rotated),
            (true, true, false)
        );
        assert_eq!(
            (side.turned, tag.turned, upright.turned),
            (true, false, false)
        );
        let mut phone = side;
        (phone.width, phone.height) = (Some(1920), Some(1080));
        assert_eq!(phone.shown(), Some((1080, 1920)));
        phone.turned = false;
        assert_eq!(phone.shown(), Some((1920, 1080)));
        // Pixels that are not square: the picture is wider or higher, never smaller.
        for (said, turned, shape, shown) in [
            ("4:3", false, 4.0 / 3.0, (2560, 1080)),
            ("4:3", true, 4.0 / 3.0, (1080, 2560)),
            ("8:9", false, 8.0 / 9.0, (1920, 1216)),
            ("0:1", false, 1.0, (1920, 1080)),
            ("3081:3080", false, 1.0, (1920, 1080)),
        ] {
            let v = serde_json::json!({ "sample_aspect_ratio": said });
            (phone.turned, phone.pixel_shape) = (turned, pixel_shape(&v));
            assert_eq!(phone.pixel_shape, shape);
            assert_eq!(phone.shown(), Some(shown), "{said}");
        }
        phone.turned = true;
        assert_eq!(phone.decoded(), Some((1080, 1920)));
    }

    #[test]
    fn hd_yuv_without_a_tag_is_told_from_tagged_small_and_transparent_pictures() {
        let of = |more: &str| {
            parse_probe(&format!(r#"{{"streams":[{{"codec_type":"video","codec_name":"h264","r_frame_rate":"30/1","avg_frame_rate":"30/1",{more}}}],"format":{{"duration":"1"}}}}"#))
                .unwrap()
                .untagged_hd
        };
        assert!(of(r#""width":1920,"height":1080,"pix_fmt":"yuv420p""#));
        assert!(of(
            r#""width":1920,"height":1080,"pix_fmt":"yuv420p10le","color_space":"unknown""#
        ));
        // A tall phone clip, narrower than 1280.
        assert!(of(r#""width":720,"height":1280,"pix_fmt":"yuv420p""#));
        assert!(!of(
            r#""width":1920,"height":1080,"pix_fmt":"yuv420p","color_space":"bt709""#
        ));
        assert!(!of(r#""width":640,"height":480,"pix_fmt":"yuv420p""#));
        assert!(!of(r#""width":1920,"height":1080,"pix_fmt":"gbrp""#));
        assert!(!of(
            r#""width":1920,"height":1080,"pix_fmt":"yuv420p","tags":{"alpha_mode":"1"}"#
        ));
    }

    #[test]
    fn vfr_uses_average_rate() {
        let v = parse_probe(r#"{"streams":[{"codec_type":"video","codec_name":"mpeg4","r_frame_rate":"30/1","avg_frame_rate":"2700/100","width":2,"height":2}],"format":{"duration":"4"}}"#).unwrap();
        assert!(v.vfr);
        assert_eq!(v.fps, Some(27.0));
    }
}
