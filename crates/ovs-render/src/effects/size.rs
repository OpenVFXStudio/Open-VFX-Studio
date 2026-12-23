//! The size a render draws a clip's effect pages at. A render whose output is smaller than the project draws them at
//! the size the clip shows at in the output (the project frame fitted into the output, at the clip's largest zoom over
//! the span, never above the project size): a 4K project rendered at 720p no longer pays the 4K effect cost. A page
//! then gets `ovs_size` (or `ovs.output`) at that size and `ovs_scale` (`ovs.scale`), drawn pixels per project pixel.
//! The frame preview (`get_frame`) keeps drawing at the project size.
//!
//! Only a chain whose every page is written for it draws smaller ([`page_scales`]): one that reads `ovs_scale`, or that
//! never works in pixels at all (no `ovs_size`, texel reads, pixel coordinates or canvas drawing). Any other chain (an
//! older page giving lengths in pixels) draws at the project size, as before, so it looks the same in every render. So
//! does a page that loads a script OVS has not read (a single-file page's sibling script, one from outside a folder
//! page's folder or from the internet, one made or fetched at run time): it may work in pixels. The scene libraries are
//! OVS's own and do not count; a page that reads the scale itself draws smaller whatever it loads.
use std::path::Path;

use crate::scene::bundle::SCENE_LIBS;
use crate::scene::sandbox::SCENE_LIBS_URL;

/// Whether a single-file page's text draws the same picture, made smaller, when it is drawn smaller than the project:
/// it reads the scale it is drawn at, or it never works in pixels and loads no script but the scene libraries.
pub fn page_scales(text: &str) -> bool {
    scales(text, false)
}

/// [`page_scales`] of a page's text; `folder`: the text is every file of a folder page, so a script the page loads
/// from inside its folder was read too.
fn scales(text: &str, folder: bool) -> bool {
    const READS_SCALE: [&str; 2] = ["ovs_scale", "ovs.scale"];
    /// A shader's pixel sizes and coordinates, and the free form's canvases (drawn in pixels).
    const IN_PIXELS: [&str; 11] = [
        "ovs_size",
        "textureSize",
        "texelFetch",
        "gl_FragCoord",
        "dFdx",
        "dFdy",
        "fwidth",
        "ovs.output",
        "ovs.input",
        "getContext",
        "ovs.width",
    ];
    READS_SCALE.iter().any(|s| text.contains(s))
        || !(loads_unread(text, folder) || IN_PIXELS.iter().any(|s| text.contains(s)))
}

/// Whether `text` loads a script that was not read with it: a `<script src>`, a static or dynamic `import` (or an
/// `export … from`) of anything but a scene library (or, in a folder page, a file inside the folder), or code loaded
/// in a way no scan can follow (an `import()` of a value, a script element made at run time, a worker, `eval`,
/// `Function`). Errs towards yes: a word in prose that looks like a load only costs the smaller drawing.
fn loads_unread(text: &str, folder: bool) -> bool {
    const RUNS_CODE: [&str; 5] = [
        "importScripts",
        "Worker",
        "SharedWorker",
        "eval",
        "Function",
    ];
    if RUNS_CODE.iter().any(|n| calls(text, n)) || makes_script_element(text) {
        return true;
    }
    let read = |spec: &str| library(spec) || (folder && inside_folder(spec));
    specifiers(text)
        .iter()
        .any(|s| !s.as_deref().is_some_and(read))
}

/// A scene library: its name in the import map, or its URL.
fn library(spec: &str) -> bool {
    SCENE_LIBS.contains(&spec)
        || spec.starts_with(SCENE_LIBS_URL)
        || spec.starts_with("/__ovs__/libs/")
}

/// A relative path that stays inside the page's folder (no scheme, not rooted, no `..`).
fn inside_folder(spec: &str) -> bool {
    !spec.is_empty()
        && !spec.starts_with(['/', '\\'])
        && !spec.contains(':')
        && !spec.split(['/', '\\']).any(|p| p == "..")
}

fn ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}

/// Byte positions where `word` stands alone in `text` (no identifier character just before or after it).
fn words<'a>(text: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    let b = text.as_bytes();
    text.match_indices(word).map(|(i, _)| i).filter(move |&i| {
        let end = i + word.len();
        (i == 0 || !ident(b[i - 1])) && b.get(end).is_none_or(|&c| !ident(c))
    })
}

/// The first byte at or after `i` that is not white space, and its position.
fn next_char(b: &[u8], mut i: usize) -> Option<(usize, u8)> {
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    b.get(i).map(|&c| (i, c))
}

/// The string literal (`'…'` or `"…"`) starting at `i`, and the byte after it.
fn literal(text: &str, i: usize) -> Option<(String, usize)> {
    let q = *text.as_bytes().get(i)?;
    if q != b'\'' && q != b'"' {
        return None;
    }
    let len = text[i + 1..].find(q as char)?;
    Some((text[i + 1..i + 1 + len].to_string(), i + 2 + len))
}

/// Whether `name(` is called in `text`.
fn calls(text: &str, name: &str) -> bool {
    let b = text.as_bytes();
    words(text, name).any(|i| next_char(b, i + name.len()).is_some_and(|(_, c)| c == b'('))
}

/// Whether `text` makes a script element (`createElement('script')`).
fn makes_script_element(text: &str) -> bool {
    let b = text.as_bytes();
    words(text, "createElement").any(|i| {
        let Some((p, b'(')) = next_char(b, i + "createElement".len()) else {
            return false;
        };
        match next_char(b, p + 1) {
            Some((q, b'\'' | b'"')) => {
                literal(text, q).is_none_or(|(s, _)| s.eq_ignore_ascii_case("script"))
            }
            // A name made at run time: it may be a script.
            Some(_) => true,
            None => false,
        }
    })
}

/// What `text` loads as scripts: each `<script src>`, each `import`/`export … from '…'`, `import '…'` and
/// `import(…)`; `None` for an `import()` of anything but a string literal.
fn specifiers(text: &str) -> Vec<Option<String>> {
    let b = text.as_bytes();
    let lower = text.to_ascii_lowercase();
    let mut out = vec![];
    for (i, _) in lower.match_indices("<script") {
        let end = lower[i..].find('>').map_or(lower.len(), |e| i + e);
        let tag = &lower[i + "<script".len()..end];
        for (k, _) in tag.match_indices("src") {
            let before = tag.as_bytes().get(k.wrapping_sub(1));
            if !before.is_some_and(u8::is_ascii_whitespace) {
                continue;
            }
            let at = i + "<script".len() + k + 3;
            let Some((eq, b'=')) = next_char(b, at) else {
                continue;
            };
            let Some((v, _)) = next_char(b, eq + 1) else {
                continue;
            };
            out.push(Some(literal(text, v).map_or_else(
                || {
                    let rest = &text[v..end.max(v)];
                    rest.split(|c: char| c.is_ascii_whitespace())
                        .next()
                        .unwrap_or("")
                        .to_string()
                },
                |(s, _)| s,
            )));
        }
    }
    for i in words(text, "from") {
        if let Some((q, b'\'' | b'"')) = next_char(b, i + 4) {
            out.push(literal(text, q).map(|(s, _)| s));
        }
    }
    for i in words(text, "import") {
        match next_char(b, i + 6) {
            Some((q, b'\'' | b'"')) => out.push(literal(text, q).map(|(s, _)| s)),
            Some((p, b'(')) => out.push(next_char(b, p + 1).and_then(|(q, _)| {
                let (s, after) = literal(text, q)?;
                matches!(next_char(b, after), Some((_, b')' | b','))).then_some(s)
            })),
            _ => {}
        }
    }
    out
}

/// The text of an effect page for [`page_scales`]: the file, or every file of the folder (as UTF-8, lossy), and whether
/// it is a folder; `None` when it cannot be read. Blocking.
fn page_text(project_dir: &Path, rel: &str) -> Option<(String, bool)> {
    let root = project_dir.join(rel.trim_end_matches('/'));
    let meta = std::fs::symlink_metadata(&root).ok()?;
    if meta.is_file() {
        return std::fs::read(&root)
            .ok()
            .map(|b| (String::from_utf8_lossy(&b).into_owned(), false));
    }
    if !meta.is_dir() {
        return None;
    }
    let mut out = String::new();
    let mut dirs = vec![root];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).ok()?.flatten() {
            let t = e.file_type().ok()?;
            if t.is_dir() {
                dirs.push(e.path());
            } else if t.is_file() {
                out.push_str(&String::from_utf8_lossy(&std::fs::read(e.path()).ok()?));
                out.push('\n');
            }
        }
    }
    Some((out, true))
}

/// Whether the effect page at `rel` (a file, or a folder of files) draws the same picture, made smaller, when it is
/// drawn smaller than the project ([`page_scales`]); a page that cannot be read does not. Blocking.
pub(crate) fn page_draws_smaller(project_dir: &Path, rel: &str) -> bool {
    page_text(project_dir, rel).is_some_and(|(t, folder)| scales(&t, folder))
}

/// The size pages draw at for an output of `out` from a project of `project`, a clip shown at most at `zoom` (its
/// transform's scale): the project frame scaled to the size it shows at in the output, times the zoom (when above 1),
/// never above the project size; even sides (at least 2).
pub fn effect_draw_size(project: (u32, u32), out: (u32, u32), zoom: f64) -> (u32, u32) {
    let (pw, ph) = (f64::from(project.0.max(1)), f64::from(project.1.max(1)));
    let fit = (f64::from(out.0) / pw).min(f64::from(out.1) / ph);
    let k = fit * if zoom > 1.0 { zoom } else { 1.0 };
    if !(k.is_finite() && k < 1.0) {
        return project;
    }
    let side = |p: f64| {
        let n = (p * k).round().max(2.0) as u32;
        n + n % 2
    };
    let (w, h) = (side(pw), side(ph));
    if w >= project.0 || h >= project.1 {
        return project;
    }
    (w, h)
}

/// The longest side a span is drawn at (what the graphics card's encoder takes).
const LONGEST: f64 = 4096.0;

/// The size the span of a clip without pages (one that is only steadied) is drawn at. As [`effect_draw_size`], and above
/// the project's size where the output shows it larger and its own picture (`source`) has the detail: a clip read
/// straight from its file has it too.
pub fn plain_draw_size(
    project: (u32, u32),
    out: (u32, u32),
    zoom: f64,
    source: (u32, u32),
) -> (u32, u32) {
    let (pw, ph) = (f64::from(project.0.max(1)), f64::from(project.1.max(1)));
    let fit = (f64::from(out.0) / pw).min(f64::from(out.1) / ph);
    let own = (f64::from(source.0) / pw).max(f64::from(source.1) / ph);
    let k = (fit * zoom.max(1.0)).min(own).min(LONGEST / pw.max(ph));
    if !(k.is_finite() && k > 1.0) {
        return effect_draw_size(project, out, zoom);
    }
    let side = |p: f64| ((p * k / 2.0).round() as u32) * 2;
    (side(pw), side(ph))
}

/// Drawn pixels per project pixel for pages drawn `w` wide in a project `project_w` wide.
pub fn draw_scale(w: u32, project_w: u32) -> f64 {
    (f64::from(w) / f64::from(project_w.max(1))).min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smaller_output_draws_at_the_size_the_clip_shows_at() {
        // 4K at 720p, 1080p at 540p: the output's size.
        assert_eq!(
            effect_draw_size((3840, 2160), (1280, 720), 1.0),
            (1280, 720)
        );
        assert_eq!(effect_draw_size((1920, 1080), (960, 540), 1.0), (960, 540));
        // A clip zoomed in twice shows at twice the size; never above the project.
        assert_eq!(
            effect_draw_size((3840, 2160), (1280, 720), 2.0),
            (2560, 1440)
        );
        assert_eq!(
            effect_draw_size((3840, 2160), (1280, 720), 4.0),
            (3840, 2160)
        );
        // Zoomed out it shows smaller still, but the pages draw at the output's size.
        assert_eq!(
            effect_draw_size((3840, 2160), (1280, 720), 0.5),
            (1280, 720)
        );
        // An output as big as the project, or bigger: the project size.
        assert_eq!(
            effect_draw_size((1920, 1080), (1920, 1080), 1.0),
            (1920, 1080)
        );
        assert_eq!(
            effect_draw_size((1280, 720), (1920, 1080), 1.0),
            (1280, 720)
        );
    }

    #[test]
    fn a_steadied_clip_keeps_the_detail_its_file_has() {
        let (hd, uhd) = ((1920, 1080), (3840, 2160));
        assert_eq!(plain_draw_size(hd, uhd, 1.0, uhd), uhd);
        // Zoomed in, in an output of the project's size.
        assert_eq!(plain_draw_size(hd, hd, 1.5, uhd), (2880, 1620));
        // No more than the file has, than is shown, or than the encoder takes.
        assert_eq!(plain_draw_size(hd, uhd, 1.0, (2560, 1440)), (2560, 1440));
        assert_eq!(plain_draw_size(hd, uhd, 1.0, hd), hd);
        assert_eq!(plain_draw_size(hd, hd, 1.0, uhd), hd);
        assert_eq!(plain_draw_size(hd, uhd, 3.0, (7680, 4320)), (4096, 2304));
        // An upright file in a wide project is as high as the frame.
        assert_eq!(plain_draw_size(hd, uhd, 1.0, (2160, 3840)), uhd);
        // A smaller output: as with pages.
        assert_eq!(plain_draw_size(hd, (960, 540), 1.0, uhd), (960, 540));
    }

    #[test]
    fn another_shape_of_output_fits_the_project_frame_into_it_on_even_sides() {
        // A portrait project in a landscape output: the frame shows 1080 high, 607.5 wide → 608.
        assert_eq!(
            effect_draw_size((2160, 3840), (1920, 1080), 1.0),
            (608, 1080)
        );
        // Odd sizes round to even ones.
        assert_eq!(effect_draw_size((1001, 1001), (333, 333), 1.0), (334, 334));
        assert_eq!(effect_draw_size((100, 100), (1, 1), 1.0), (2, 2));
    }

    #[test]
    fn the_scale_is_drawn_pixels_per_project_pixel() {
        assert_eq!(draw_scale(1280, 3840), 1.0 / 3.0);
        assert_eq!(draw_scale(1920, 1920), 1.0);
    }

    #[test]
    fn a_page_draws_smaller_when_it_reads_the_scale_or_never_works_in_pixels() {
        let builtin = |n: &str| {
            std::fs::read_to_string(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../playbooks/effects")
                    .join(format!("{n}.html")),
            )
            .unwrap()
        };
        for n in ["glitch", "vignette", "chromatic-aberration", "film-grain"] {
            assert!(page_scales(&builtin(n)), "{n}");
        }
        // Lengths in pixels without the scale: drawn at the project size.
        assert!(!page_scales(
            "ovs.shader({glsl: `void main() { ovs_color = texture(ovs_input, ovs_uv + 4.0 / ovs_size); }`})"
        ));
        assert!(!page_scales(
            "const c = ovs.output.getContext('2d'); ovs.onFrame(() => c.fillText('hi', 40, 40))"
        ));
        assert!(!page_scales("ivec2 p = ivec2(gl_FragCoord.xy);"));
        // The free form reading the scale.
        assert!(page_scales(
            "const c = ovs.output.getContext('2d'); ovs.onFrame(() => { c.font = `${40 * ovs.scale}px a` })"
        ));
        // Only the picture's own coordinates.
        assert!(page_scales(
            "ovs.shader({glsl: `void main() { ovs_color = texture(ovs_input, ovs_uv) * 0.5; }`})"
        ));
    }

    const PIXEL_FREE: &str =
        "ovs.shader({glsl: `void main() { ovs_color = texture(ovs_input, ovs_uv) * 0.5; }`})";

    #[test]
    fn a_page_that_loads_a_script_it_does_not_hold_keeps_the_project_size() {
        let page = |head: &str, body: &str| {
            format!(
                "<!-- ovs-effect: {{\"title\":\"T\",\"about\":\"a\",\"settings\":[]}} -->\n<!doctype html><html><head>{head}</head><body><script type=\"module\">{body}</script></body></html>"
            )
        };
        // Pixel-free itself, but a script it loads (a sibling file, the internet) is not looked at.
        for head in [
            "<script src=\"glow.js\"></script>",
            "<script src='./lib/glow.js'></script>",
            "<SCRIPT defer SRC=https://cdn.example.com/glow.js></SCRIPT>",
            "<script type=\"module\" src=\"//cdn.example.com/glow.js\"></script>",
        ] {
            assert!(!page_scales(&page(head, PIXEL_FREE)), "{head}");
        }
        for body in [
            "import { glow } from './glow.js'; glow()",
            "import {glow} from \"https://esm.sh/glow\"; glow()",
            "import './side-effect.js'",
            "export * from '../shared/glow.js'",
            "const m = await import('./glow.js')",
            "const m = await import(name)",
            "const s = document.createElement('script'); s.src = 'glow.js'",
            "new Worker('w.js')",
            "importScripts('w.js')",
            "eval(code)",
            "const f = new Function('a', code)",
        ] {
            assert!(
                !page_scales(&page("", &format!("{body};\n{PIXEL_FREE}"))),
                "{body}"
            );
        }
        // The scene libraries are OVS's own: a page that imports them is looked at as before.
        for body in [
            "import * as THREE from 'three'",
            "import anime from \"animejs\"",
            "const d3 = await import('d3')",
            "import * as THREE from 'http://ovs-scene.invalid/__ovs__/libs/three.js'",
        ] {
            assert!(
                page_scales(&page("", &format!("{body};\n{PIXEL_FREE}"))),
                "{body}"
            );
        }
        // A page that reads the scale itself draws smaller whatever it loads.
        assert!(page_scales(&page(
            "<script src=\"glow.js\"></script>",
            "ovs.shader({glsl: `uniform float ovs_scale; void main() { ovs_color = texture(ovs_input, ovs_uv); }`})"
        )));
    }

    #[test]
    fn a_folder_page_is_looked_at_with_the_scripts_it_holds() {
        let dir =
            std::env::temp_dir().join(format!("ovs page scales {:08x} 효과", fastrand::u32(..)));
        let write = |rel: &str, text: &str| {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        let index = "<!doctype html><html><head><script type=\"module\" src=\"./main.js\"></script></head></html>";
        // Its own script, pixel-free: smaller.
        write("effects/glow/index.html", index);
        write("effects/glow/main.js", PIXEL_FREE);
        assert!(page_draws_smaller(&dir, "effects/glow/"));
        // Its own script works in pixels: the project size.
        write("effects/px/index.html", index);
        write(
            "effects/px/main.js",
            "const c = ovs.output.getContext('2d')",
        );
        assert!(!page_draws_smaller(&dir, "effects/px/"));
        // A script from outside the folder or the internet: not looked at, the project size.
        write("effects/far/index.html", index);
        write(
            "effects/far/main.js",
            &format!("import {{ g }} from 'https://esm.sh/glow';\n{PIXEL_FREE}"),
        );
        assert!(!page_draws_smaller(&dir, "effects/far/"));
        write("effects/up/index.html", index);
        write(
            "effects/up/main.js",
            &format!("import {{ g }} from '../shared.js';\n{PIXEL_FREE}"),
        );
        assert!(!page_draws_smaller(&dir, "effects/up/"));
        // A single-file page with a sibling script: the project size; without one, smaller.
        write(
            "effects/one.html",
            &format!("<script src=\"one.js\"></script><script>{PIXEL_FREE}</script>"),
        );
        write("effects/one.js", PIXEL_FREE);
        assert!(!page_draws_smaller(&dir, "effects/one.html"));
        write(
            "effects/two.html",
            &format!("<script>{PIXEL_FREE}</script>"),
        );
        assert!(page_draws_smaller(&dir, "effects/two.html"));
        // A page that cannot be read: the project size.
        assert!(!page_draws_smaller(&dir, "effects/gone.html"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
