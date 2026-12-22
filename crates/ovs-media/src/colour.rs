//! The one colour space of the pictures OVS makes: BT.709, limited range, with every tag set.
//!
//! All of the tags matter. A browser that does not find them whole takes a small picture for BT.601, and shows such a one
//! through BT.601's primaries as well, which the render (ffmpeg's scaler) does not: up to 50 levels apart on a strong
//! colour. ffmpeg takes every picture without a matrix for BT.601, whatever its size.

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

/// The tags in the H.264 stream itself: not every encoder writes what its frames say.
const H264_TAGS: &str = "h264_metadata=video_full_range_flag=0:colour_primaries=1:transfer_characteristics=1:matrix_coefficients=1";

/// The filters from a picture (of the probed file `from`, else RGB) to BT.709 in `pix_fmt`, scaled to `size` (`w:h`) on
/// the way. Primaries stay as they are, as in the render.
pub(crate) fn to_709(size: Option<&str>, from: Option<&Probe>, pix_fmt: &str) -> String {
    let mut o: Vec<&str> = size.into_iter().collect();
    if from.is_some_and(|p| p.untagged_hd) {
        o.push("in_color_matrix=bt709");
    }
    o.extend(["out_color_matrix=bt709", "out_range=tv"]);
    if !from.is_some_and(|p| p.holds_709) {
        // Its values change: exactly, as in [`READ`].
        o.push("flags=bicubic+accurate_rnd+full_chroma_int");
    }
    format!("scale={},format={pix_fmt},{TAG_709}", o.join(":"))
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
    let mut a = vec!["-vf".to_string(), to_709(None, None, pix_fmt)];
    a.extend(stream_tags(encoder));
    a
}

/// [`to_709`] for a filter graph of the caller's own, without a change of size.
pub fn picture_to_709(pix_fmt: &str) -> String {
    to_709(None, None, pix_fmt)
}
