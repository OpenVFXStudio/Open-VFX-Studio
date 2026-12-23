//! The wheels, curves and LUT of a colour block as ffmpeg filters (pro editor, stage 4). They follow the five basic
//! values (compose/color.rs) and stand for the same arithmetic the preview's shader reads as a table
//! (`ovs_project::grade`): one `lutrgb` with the wheels and curves written out, then `lut3d`.
//!
//! A function of a picture ([`GradeValues`] in, filters on an RGBA picture out), so whatever has a picture can be graded.
//!
//! `lut3d` has no strength: at less than all of it the picture is split, one copy goes through the LUT, each is scaled
//! by its share (a `lutrgb`, which takes commands) and the two are added. `blend` waits for both copies, so the
//! commands of the filters behind it need a `sendcmd` of their own there ([`Grade::filters`]).
use std::collections::HashMap;
use std::path::Path;

use ovs_project::grade::{Cube, CurvePiece, CurvePoint, GradeValues, curve_pieces};

use super::graph::{escape_filter_text, sec};
use super::pick;
use super::resolve::Layer;
use crate::RenderError;
use crate::js::js_num;

/// What the grade needs over the frames of a chunk.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GradeUse {
    /// The wheels or curves change something on some frame.
    pub table: bool,
    /// The LUT, as `lut3d` reads it ([`lut_files`]), when it shows on some frame.
    pub lut: Option<String>,
    /// The LUT shows in part on some frame.
    pub mixed: bool,
    /// The prepared table of the one colour all of the block's colour is kept to ([`super::pick`]).
    pub pick: Option<String>,
}

impl GradeUse {
    /// `file` is the prepared LUT of the layer, if it has one.
    pub fn of<'a>(
        frames: impl IntoIterator<Item = Option<&'a GradeValues>>,
        file: Option<&str>,
    ) -> GradeUse {
        let mut u = GradeUse::default();
        for g in frames.into_iter().flatten() {
            u.table |= !g.is_table_neutral();
            if g.lut.is_some() {
                if g.lut_strength > 0.0 {
                    u.lut = file.map(str::to_owned);
                }
                u.mixed |= g.lut_strength < 1.0;
            }
        }
        u.mixed &= u.lut.is_some();
        u
    }

    pub fn any(&self) -> bool {
        self.table || self.lut.is_some()
    }

    /// Whether [`grade_filters`] sends the commands of filter instance `target` itself: the shares, and what stands
    /// behind the blend.
    pub fn sends(&self, target: &str, idx: usize) -> bool {
        if self.pick.is_some() {
            return super::pick::sends(target, idx);
        }
        self.mixed
            && (target == format!("lutrgb@p{idx}")
                || target == format!("lutrgb@q{idx}")
                || is_behind(target, idx))
    }
}

/// Whether filter instance `target` of input `idx` comes after the grade in the layer's chain.
pub(crate) fn is_behind(target: &str, idx: usize) -> bool {
    ["drawbox@w", "colorchannelmixer@o", "rotate@r", "scale@s"]
        .iter()
        .any(|f| {
            target
                .strip_prefix(f)
                .is_some_and(|r| r.split('_').next() == Some(&idx.to_string()))
        })
}

/// The options with one frame's values, as (filter instance, option, value): the filters' text at the start of a chunk
/// and, for those that change, the per-frame commands. Instances are `lutrgb@l{idx}` (the table), `lutrgb@p{idx}` and
/// `lutrgb@q{idx}` (the shares of the picture and of the LUT's).
pub fn grade_options(
    g: Option<&GradeValues>,
    idx: usize,
    used: &GradeUse,
) -> Vec<(String, &'static str, String)> {
    let g = g.unwrap_or(&GradeValues::NEUTRAL);
    let mut out = vec![];
    if used.table {
        for (c, o) in ["r", "g", "b"].into_iter().enumerate() {
            out.push((format!("lutrgb@l{idx}"), o, table_expr(g, c)));
        }
    }
    if used.mixed {
        let s = share(g.lut_strength);
        for (name, k) in [("p", 1.0 - s), ("q", s)] {
            let e = format!("floor(val*{}+0.5)", sec(k));
            for o in ["r", "g", "b"] {
                out.push((format!("lutrgb@{name}{idx}"), o, e.clone()));
            }
        }
    }
    out
}

/// How much of the LUT shows, to the six places the filter text holds.
fn share(s: f64) -> f64 {
    crate::js::js_round(s.clamp(0.0, 1.0) * 1e6) / 1e6
}

/// The `sendcmd` for the commands of the filter instances a test picks (None without any).
pub type Sends<'a> = dyn Fn(&dyn Fn(&str) -> bool) -> Option<String> + 'a;

/// The filters with one frame's values. `send` gives the `sendcmd` for the commands of the instances it is asked for
/// (empty for none): the shares' own go in front of them, and those of the filters that follow behind the blend.
pub fn grade_filters(
    g: Option<&GradeValues>,
    idx: usize,
    used: &GradeUse,
    send: &Sends<'_>,
) -> Vec<String> {
    let options = grade_options(g, idx, used);
    let filter = |name: String| {
        let o: Vec<String> = options
            .iter()
            .filter(|(t, _, _)| *t == name)
            .map(|(_, o, v)| format!("{o}='{v}'"))
            .collect();
        format!("{name}={}", o.join(":"))
    };
    let mut out = vec![];
    if used.table {
        out.push(filter(format!("lutrgb@l{idx}")));
    }
    let Some(file) = &used.lut else {
        return out;
    };
    let lut = format!("lut3d=file={}", escape_filter_text(file));
    if !used.mixed {
        out.push(lut);
        return out;
    }
    let with = |name: &str| {
        let name = format!("lutrgb@{name}{idx}");
        let cmd = send(&|t| t == name).map_or(String::new(), |c| format!("{c},"));
        format!("{cmd}{}", filter(name))
    };
    let behind = send(&|t| is_behind(t, idx)).map_or(String::new(), |c| format!(",{c}"));
    out.push(format!(
        "split[gp{idx}][gq{idx}];[gp{idx}]{}[gr{idx}];[gq{idx}]{lut},{}[gs{idx}];\
         [gr{idx}][gs{idx}]blend=c0_mode=addition:c1_mode=addition:c2_mode=addition:c3_mode=normal{behind},format=rgba",
        with("p"),
        with("q"),
    ));
    out
}

/// The wheels and curves of channel `c` as a `lutrgb` expression: `GradeValues::table` written out, a level in and a
/// level out. Nothing in it needs more than a comma escaped (no `;`, no `:`).
fn table_expr(g: &GradeValues, c: usize) -> String {
    let (lift, gamma, gain) = (g.lift[c], g.gamma[c], g.gain[c]);
    let mut e = "val/255".to_string();
    if lift != 0.0 {
        e = format!("({e}+{}*(1-{e}))", js_num(0.5 * lift));
    }
    if gain != 0.0 {
        e = format!("{e}*{}", js_num(1.0 + gain));
    }
    if lift != 0.0 || gain != 0.0 {
        e = format!("clip({e},0,1)");
    }
    if gamma != 0.0 {
        e = format!("pow({e},{})", js_num(2f64.powf(-gamma)));
    }
    for (r, p) in g.curves(c).enumerate() {
        e = curve_expr(p, &e, r);
    }
    format!("floor(clip({e},0,1)*255+0.5)")
}

/// A curve of the expression `x`, kept in register `r`.
fn curve_expr(points: &[CurvePoint], x: &str, r: usize) -> String {
    let (first, last) = (points[0], points[points.len() - 1]);
    let mut e = pieces_expr(&curve_pieces(points), r);
    if first[0] > 0.0 {
        e = format!(
            "if(lt(ld({r}),{}),{},{e})",
            js_num(first[0]),
            js_num(first[1])
        );
    }
    format!(
        "if(gte(st({r},{x}),{}),{},{e})",
        js_num(last[0]),
        js_num(last[1])
    )
}

/// The piece the register's value falls in, found by halves (ffmpeg allows an expression only so deep).
fn pieces_expr(pieces: &[CurvePiece], r: usize) -> String {
    if let [p] = pieces {
        let t = if p.x == 0.0 {
            format!("ld({r})")
        } else {
            format!("(ld({r})-{})", js_num(p.x))
        };
        let [y, m, c2, c3] = [p.y, p.m, p.c2, p.c3].map(js_num);
        return if p.c2 == 0.0 && p.c3 == 0.0 {
            format!("{y}+{t}*{m}")
        } else {
            format!("{y}+{t}*({m}+{t}*({c2}+{t}*{c3}))")
        };
    }
    let (a, b) = pieces.split_at(pieces.len() / 2);
    format!(
        "if(lt(ld({r}),{}),{},{})",
        js_num(b[0].x),
        pieces_expr(a, r),
        pieces_expr(b, r)
    )
}

/// The LUTs a render uses, by their project path, each as a file `lut3d` reads: checked, brought to 0..1 and written
/// once to `cache/luts/`, named by its contents (a changed LUT is another file, so the chunks showing it are made again).
/// `luts` is what [`luts_of`] gives.
pub async fn lut_files(
    luts: Vec<(String, String)>,
    project_dir: &Path,
) -> Result<HashMap<String, String>, RenderError> {
    let mut out = HashMap::new();
    for (lut, item) in luts {
        let file = prepared_lut(project_dir, &lut)
            .await
            .map_err(|e| RenderError::BadRequest(format!("{e} (clip {item})")))?;
        out.insert(lut, file);
    }
    Ok(out)
}

/// The LUTs a layer's colour block uses by name: its own, and the table of the one colour it is kept to.
pub(crate) fn names_of(l: &Layer) -> impl Iterator<Item = String> {
    let c = l.color.as_ref();
    let pick = c.and_then(|c| c.pick.as_deref()).map(pick::table_name);
    c.and_then(|c| c.lut.clone()).into_iter().chain(pick)
}

/// The LUTs `layers` use, each once, with the first clip that uses it.
pub fn luts_of<'a>(layers: impl IntoIterator<Item = &'a Layer>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for l in layers {
        for lut in names_of(l) {
            if !out.iter().any(|(o, _)| *o == lut) {
                out.push((lut, l.item_id.clone()));
            }
        }
    }
    out
}

/// The LUT at project path `lut`; the message of a failure names it.
pub fn read_lut(project_dir: &Path, lut: &str) -> Result<Cube, String> {
    if !ovs_project::grade::is_lut_path(lut) {
        return Err(format!("{lut} is not a .cube file in luts/"));
    }
    let bytes = std::fs::read(project_dir.join(lut))
        .map_err(|e| format!("the LUT {lut} cannot be read: {e}"))?;
    Cube::parse(&String::from_utf8_lossy(&bytes)).map_err(|e| format!("the LUT {lut}: {e}"))
}

async fn prepared_lut(project_dir: &Path, lut: &str) -> Result<String, String> {
    let (dir, lut) = (project_dir.to_path_buf(), lut.to_string());
    let to = ovs_media::cache_of(project_dir).join("luts");
    tokio::task::spawn_blocking(move || {
        let cube = match pick::table_colour(&lut) {
            Some(color) => pick::table_cube(color),
            None => read_lut(&dir, &lut)?,
        };
        let text = cube.for_ffmpeg();
        let file = to.join(format!("{}.cube", crate::scene::sha(&[text.as_bytes()])));
        if !file.is_file() {
            ovs_disk::write_whole(&file, text)
                .map_err(|e| format!("the LUT {lut} cannot be prepared: {e}"))?;
        }
        Ok(file.to_string_lossy().replace('\\', "/"))
    })
    .await
    .map_err(|e| e.to_string())?
}
