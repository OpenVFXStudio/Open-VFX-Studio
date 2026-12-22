//! "One colour only" as ffmpeg filters: the colour block (its five values, wheels, curves and LUT) runs on a copy of the
//! picture, which `maskedmerge` lays over the picture itself by how near each pixel is to the picked colour.
//!
//! The nearness is `ovs_project::pick`'s table as a `lut3d` (a file of its own, [`table_name`]), then range, edge and
//! invert as a `lutrgb`, which takes commands, so both can have keys. The preview's shader (`grade.frag`) reads the same
//! table; `tests/color_parity.rs` compares the two pictures.
use ovs_project::grade::Cube;
use ovs_project::pick::{PICK_SIZE, PickValues, pick_table};

use super::grade::{Sends, is_behind};
use super::graph::{escape_filter_text, sec};

/// The name of a picked colour's table among a render's LUTs ([`super::grade::lut_files`]).
pub fn table_name(color: &str) -> String {
    format!("pick:{}", color.to_ascii_lowercase())
}

/// The colour a LUT name stands for, when it is a picked colour's table.
pub(crate) fn table_colour(name: &str) -> Option<&str> {
    name.strip_prefix("pick:")
}

/// The table of `color` as a LUT that shows the distance as a grey.
pub fn table_cube(color: &str) -> Cube {
    Cube {
        title: None,
        size: PICK_SIZE,
        values: pick_table(color)
            .into_iter()
            .map(|d| [u16::from(d) * 257; 3])
            .collect(),
    }
}

/// The options of the filter that makes a share of the distance, `lutrgb@n{idx}`, as (instance, option, value).
pub fn pick_options(p: Option<&PickValues>, idx: usize) -> Vec<(String, &'static str, String)> {
    let e = p.map_or_else(|| "255".to_string(), level_expr);
    ["r", "g", "b"]
        .into_iter()
        .map(|o| (format!("lutrgb@n{idx}"), o, e.clone()))
        .collect()
}

/// `ovs_project::pick::pick_level` written out.
fn level_expr(p: &PickValues) -> String {
    let far = sec((p.range + p.edge) * 255.0);
    let on = if p.edge > 0.0 {
        format!(
            "floor(clip(({far}-val)/{},0,1)*255+0.5)",
            sec(p.edge * 255.0)
        )
    } else {
        format!("255*lte(val,{far})")
    };
    if p.invert { format!("255-{on}") } else { on }
}

/// Whether [`pick_filters`] sends the commands of filter instance `target` itself: those of the filters inside, and of
/// what stands behind the merge.
pub(crate) fn sends(target: &str, idx: usize) -> bool {
    is_inside(target, idx) || target == format!("lutrgb@n{idx}") || is_behind(target, idx)
}

fn is_inside(target: &str, idx: usize) -> bool {
    [
        "colorlevels@c",
        "colortemperature@t",
        "huesaturation@h",
        "vibrance@b",
        "lutrgb@l",
        "lutrgb@p",
        "lutrgb@q",
    ]
    .iter()
    .any(|f| target == format!("{f}{idx}"))
}

/// The colour filters `inside` kept to the parts of the picture near `p`; `table` is its prepared table. `mixed`: the
/// LUT among them shows in part and sends the commands of its shares itself.
pub fn pick_filters(
    p: Option<&PickValues>,
    idx: usize,
    table: &str,
    inside: &[String],
    mixed: bool,
    send: &Sends<'_>,
) -> String {
    let before = |c: Option<String>| c.map_or(String::new(), |c| format!("{c},"));
    let shares = |t: &str| t == format!("lutrgb@p{idx}") || t == format!("lutrgb@q{idx}");
    let changes = before(send(&|t| is_inside(t, idx) && !(mixed && shares(t))));
    let near = before(send(&|t| t == format!("lutrgb@n{idx}")));
    let behind = send(&|t| is_behind(t, idx)).map_or(String::new(), |c| format!(",{c}"));
    let level: Vec<String> = pick_options(p, idx)
        .into_iter()
        .map(|(_, o, v)| format!("{o}='{v}'"))
        .collect();
    format!(
        "split=3[pka{idx}][pkb{idx}][pkc{idx}];\
         [pka{idx}]format=gbrap[pkd{idx}];\
         [pkb{idx}]{changes}{},format=gbrap[pke{idx}];\
         [pkc{idx}]lut3d=file={},{near}lutrgb@n{idx}={},format=gbrap[pkf{idx}];\
         [pkd{idx}][pke{idx}][pkf{idx}]maskedmerge=planes=7{behind},format=rgba",
        inside.join(","),
        escape_filter_text(table),
        level.join(":"),
    )
}
