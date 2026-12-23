//! A clip's chroma key as ffmpeg filters. The numbers behind `range`, `edge` and `spill` are the ones of
//! packages/project/src/chroma.ts, which the preview's shader (`apps/studio/src/preview/key.frag`) takes;
//! `tests/cut_parity.rs` compares the two pictures.
use super::graph::sec;
use ovs_project::Chroma;

/// `range` and `edge` at 1, as a distance between two colours.
const REACH: f64 = 0.4;

/// The whole filter-graph parts that cut the key's colour out of the RGBA picture `[from]` and take its cast off what
/// stays, ending in `[to]`. The colours stay the picture's own (only the key's alpha is worked out in YUV), and an alpha
/// the picture had (a mask, a file with one) is kept: `chromakey` and `alphamerge` would each overwrite it. The YUV is
/// BT.601 whatever the output is: `chromakey` turns the key's own colour into that.
pub fn key_filters(c: &Chroma, idx: usize, from: &str, to: &str) -> Vec<String> {
    let similarity = (c.range * REACH).max(1e-5);
    let blend = c.edge * REACH;
    let (u, v) = chroma_of(&c.color);
    let mut out = vec![
        format!("[{from}]split=3[kc{idx}][ka{idx}][kk{idx}]"),
        format!("[ka{idx}]alphaextract[kb{idx}]"),
        format!(
            "[kk{idx}]scale=out_color_matrix=bt601:out_range=tv,format=yuva444p,chromakey=color=0x00{u:02x}{v:02x}:yuv=1:similarity={}:blend={},alphaextract[kd{idx}]",
            sec(similarity),
            sec(blend)
        ),
        format!("[kb{idx}][kd{idx}]blend=all_mode=multiply[ke{idx}]"),
    ];
    let spill = c.spill;
    let despill = match spill_of(&c.color) {
        Some(ty) if spill > 0.0 => {
            let scales = if ty == "green" {
                format!("green=-{}:blue=0", sec(spill))
            } else {
                format!("green=0:blue=-{}", sec(spill))
            };
            format!(",despill=type={ty}:mix=0.5:expand=0:red=0:{scales}")
        }
        _ => String::new(),
    };
    out.push(format!("[kc{idx}][ke{idx}]alphamerge{despill}[{to}]"));
    out
}

/// The key's chroma as BT.601, limited range (`keyNumbers`, libavfilter/vf_chromakey.c RGB_TO_U and RGB_TO_V). It is
/// given to `chromakey` worked out: handed an RGB colour, newer ffmpegs turn it into another YUV than the picture's.
fn chroma_of(color: &str) -> (i32, i32) {
    let part = |i: usize| i32::from_str_radix(&color[i..i + 2], 16).unwrap_or(0);
    let (r, g, b) = (part(1), part(3), part(5));
    (
        ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128,
        ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128,
    )
}

/// Which colour a key's screen throws on the subject: none for one that is neither green nor blue.
fn spill_of(color: &str) -> Option<&'static str> {
    let part = |i: usize| u8::from_str_radix(&color[i..i + 2], 16).unwrap_or(0);
    let (r, g, b) = (part(1), part(3), part(5));
    if g > r && g >= b {
        Some("green")
    } else if b > r && b > g {
        Some("blue")
    } else {
        None
    }
}
