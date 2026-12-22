//! The one colour space of the pictures OVS makes: BT.709, limited range, with every tag set.
//!
//! All of the tags matter. A browser that does not find them whole takes a small picture for BT.601, and shows such a one
//! through BT.601's primaries as well, which the render (ffmpeg's scaler) does not: up to 50 levels apart on a strong
//! colour. ffmpeg takes every picture without a matrix for BT.601, whatever its size.

use crate::Result;
use crate::hdr::{self, Hdr};
use crate::probe::Probe;

/// Marks a picture that holds BT.709 values as such (no pixel changes).
pub const TAG_709: &str =
    "setparams=range=tv:colorspace=bt709:color_primaries=bt709:color_trc=bt709";

/// Turns a YUV picture into RGB (the format named after it) in exact arithmetic. ffmpeg's own quick one rounds down: one to
/// three levels darker on every channel each time. An RGB picture passes untouched.
pub const READ: &str = "scale=flags=bicubic+accurate_rnd+full_chroma_int";

/// [`READ`] for a picture without a colour tag whose values are BT.709 ([`crate::Probe::untagged_hd`]).
pub const READ_AS_709: &str =
    "scale=in_color_matrix=bt709:flags=bicubic+accurate_rnd+full_chroma_int";

/// Takes the word on its colours off an RGB picture that becomes a PNG (no pixel changes). ffmpeg would write "BT.709's curve"
/// into the file, which a browser obeys: it shows the picture up to 13 levels darker than the video, which it shows as it is.
/// Without a word the picture is sRGB to everyone, and looks like the preview and the export.
pub const UNLABELLED: &str = "setparams=color_primaries=unknown:color_trc=unknown";

/// What makes a conversion exact, as in [`READ`].
const EXACT: &str = "flags=bicubic+accurate_rnd+full_chroma_int";

/// The tags in the H.264 stream itself: not every encoder writes what its frames say.
const H264_TAGS: &str = "h264_metadata=video_full_range_flag=0:colour_primaries=1:transfer_characteristics=1:matrix_coefficients=1";

/// How the colours of a source are read ([`Probe::colours`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colours {
    /// As its tags say, or as BT.601 without any: ffmpeg does that by itself.
    Said,
    /// As BT.709, though it has no tag ([`Probe::untagged_hd`]).
    Plain709,
    /// As HDR in BT.2020 that becomes natural BT.709 ([`Probe::hdr`]).
    Hdr(Hdr),
}

impl Colours {
    /// The filters that turn such a picture into RGB as BT.709, straight before the `format` the caller wants. `size`
    /// (options of `scale`, as `w=-2:h=540`) scales it on the way.
    pub fn read(self, size: Option<&str>) -> Result<String> {
        let read = match self {
            Colours::Said => READ,
            Colours::Plain709 => READ_AS_709,
            Colours::Hdr(h) => return Ok(format!("{},{READ}", hdr_to_rgb(h, size)?)),
        };
        Ok(match size {
            Some(s) => format!("{read}:{s}"),
            None => read.into(),
        })
    }

    /// The filters that make a PNG of such a picture, as [`Colours::read`]: it looks like the video in a browser too.
    pub fn read_picture(self) -> Result<String> {
        Ok(format!("{},format=rgb24,{UNLABELLED}", self.read(None)?))
    }
}

/// An HDR picture as BT.709 R'G'B' in 16 bits (quicker than 10 or 12 in ffmpeg), and tagged so: a PNG made of it would else say that it is HDR. Its
/// transparency stays. `size` comes first, as a small picture is quicker to convert.
fn hdr_to_rgb(h: Hdr, size: Option<&str>) -> Result<String> {
    let table = hdr::table(h)?.to_string_lossy().replace('\\', "/");
    let size = size.map(|s| format!("{s}:")).unwrap_or_default();
    Ok(format!(
        "scale={size}in_color_matrix=bt2020:{EXACT},format=gbrp16le|gbrap16le,lut3d=file={}:interp=tetrahedral,setparams=color_primaries=bt709:color_trc=bt709",
        escape_filter_text(&table)
    ))
}

/// Escapes for the option level (`\ ' :`) and then the filtergraph level (`\ ' [ ] , ;`).
pub fn escape_filter_text(s: &str) -> String {
    let mut l1 = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '\'' | ':') {
            l1.push('\\');
        }
        l1.push(c);
    }
    let mut l2 = String::with_capacity(l1.len());
    for c in l1.chars() {
        if matches!(c, '\\' | '\'' | '[' | ']' | ',' | ';') {
            l2.push('\\');
        }
        l2.push(c);
    }
    l2
}

/// The filters from a picture of the probed file `from` to BT.709 in `pix_fmt`, scaled to `size` (`w:h`) on the way.
/// Primaries stay as they are, as in the render, except an HDR picture's.
pub(crate) fn to_709(size: Option<&str>, from: &Probe, pix_fmt: &str) -> Result<String> {
    if let Some(h) = from.hdr {
        let rgb = hdr_to_rgb(h, size)?;
        return Ok(format!("{rgb},{}", picture_to_709(pix_fmt)));
    }
    let mut o: Vec<&str> = size.into_iter().collect();
    if from.untagged_hd {
        o.push("in_color_matrix=bt709");
    }
    o.extend(["out_color_matrix=bt709", "out_range=tv"]);
    if !from.holds_709 {
        // Its values change.
        o.push(EXACT);
    }
    Ok(format!("scale={},format={pix_fmt},{TAG_709}", o.join(":")))
}

/// The filters from a picture of `from` to a JPEG's colours (BT.601, full range), at `width`×`height`: `None` where the
/// plain scaler does it right by itself.
pub(crate) fn hdr_to_jpeg(from: &Probe, width: u32, height: u32) -> Result<Option<String>> {
    let Some(h) = from.hdr else { return Ok(None) };
    let rgb = hdr_to_rgb(h, Some(&format!("{width}:{height}")))?;
    Ok(Some(format!(
        "{rgb},scale=out_color_matrix=bt601:out_range=pc:{EXACT},format=yuvj420p"
    )))
}

/// The arguments that make an encoder write the tags of its BT.709 pictures into the stream (none for one that is not
/// H.264: those take them from the frames).
pub(crate) fn stream_tags(encoder: &str) -> Vec<String> {
    if crate::H264_CANDIDATES.contains(&encoder) {
        vec!["-bsf:v".into(), H264_TAGS.into()]
    } else {
        vec![]
    }
}

/// The output arguments that write RGB frames (a model's) as BT.709 in `pix_fmt` with `encoder`.
pub fn rgb_to_709(encoder: &str, pix_fmt: &str) -> Vec<String> {
    let mut a = vec!["-vf".to_string(), picture_to_709(pix_fmt)];
    a.extend(stream_tags(encoder));
    a
}

/// The filters that turn an RGB picture into BT.709 in `pix_fmt`, for a filter graph of the caller's own.
pub fn picture_to_709(pix_fmt: &str) -> String {
    format!("scale=out_color_matrix=bt709:out_range=tv:{EXACT},format={pix_fmt},{TAG_709}")
}
