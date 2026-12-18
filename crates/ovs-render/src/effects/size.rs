//! The size a render draws a clip's effect pages at. A render whose output is smaller than the project draws them at
//! the size the clip shows at in the output (the project frame fitted into the output, at the clip's largest zoom over
//! the span, never above the project size): a 4K project rendered at 720p no longer pays the 4K effect cost. A page
//! then gets `ovs_size` (or `ovs.output`) at that size and `ovs_scale` (`ovs.scale`), drawn pixels per project pixel.
//! The frame preview (`get_frame`) keeps drawing at the project size.
//!
//! Only a chain whose every page is written for it draws smaller ([`page_scales`]): one that reads `ovs_scale`, or that
//! never works in pixels at all (no `ovs_size`, texel reads, pixel coordinates or canvas drawing). Any other chain (an
//! older page giving lengths in pixels) draws at the project size, as before, so it looks the same in every render.
use std::path::Path;

/// Whether a page's text (its file, or every file of its folder) draws the same picture, made smaller, when it is
/// drawn smaller than the project: it reads the scale it is drawn at, or it never works in pixels.
pub fn page_scales(text: &str) -> bool {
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
    READS_SCALE.iter().any(|s| text.contains(s)) || !IN_PIXELS.iter().any(|s| text.contains(s))
}

/// The text of an effect page for [`page_scales`]: the file, or every file of the folder (as UTF-8, lossy); `None`
/// when it cannot be read. Blocking.
pub(crate) fn page_text(project_dir: &Path, rel: &str) -> Option<String> {
    let root = project_dir.join(rel.trim_end_matches('/'));
    let meta = std::fs::symlink_metadata(&root).ok()?;
    if meta.is_file() {
        return std::fs::read(&root)
            .ok()
            .map(|b| String::from_utf8_lossy(&b).into_owned());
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
    Some(out)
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
}
