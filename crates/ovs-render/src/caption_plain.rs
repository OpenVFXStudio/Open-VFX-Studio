//! Captions without a look (older projects). One that fits on its lines is written with `drawtext` as it always was
//! (compose/graph.rs), byte for byte; one wider than the picture ran off both sides, so it gets a look of the same size
//! and letters and wraps. So does one with a letter that font lacks: the browser takes it from another. TS twin, for the preview: `packages/scene/src/caption-plain.ts`.
use std::sync::OnceLock;

use ovs_project::CaptionLook;

use crate::captions::CaptionSizes;
use crate::compose::graph::default_font;
use crate::compose::resolve::{Layer, LayerSource};

/// Project pixels, whatever the project's size.
pub(crate) const PLAIN_SIZE: i64 = 56;

/// What a wrapped one is drawn with: `drawtext`'s letters, their last line 12 % above the bottom.
pub(crate) fn plain_look(height: u32) -> CaptionLook {
    CaptionLook {
        size: Some(PLAIN_SIZE as _),
        weight: Some(400),
        outline: Some(4),
        width: Some(90),
        dy: Some(-((height as f64 * 0.04).round() as i64) as _),
        ..Default::default()
    }
}

/// Gives the captions of `layers` that have no look one that wraps, when they are wider than the picture or have a letter
/// `drawtext`'s font lacks. True: some were.
pub fn wrap_plain(layers: &mut [Layer], sizes: CaptionSizes) -> bool {
    let mut any = false;
    for l in layers {
        if let LayerSource::Text { text, look, .. } = &mut l.source
            && look.is_none()
            && (too_wide(text, sizes) || lacks_letters(text))
        {
            *look = Some(plain_look(sizes.height));
            any = true;
        }
    }
    any
}

/// Whether a letter is not in the font `drawtext` writes with: it would draw an empty box.
fn lacks_letters(text: &str) -> bool {
    // Letters every one of these fonts has: no font is read for most lines.
    let mut rare = (text.chars())
        .filter(|c| !c.is_ascii() && !c.is_whitespace() && !('가'..='힣').contains(c))
        .peekable();
    rare.peek().is_some()
        && font().is_some_and(|f| rare.any(|c| f.glyph(c).is_none_or(|glyph| glyph == 0)))
}

fn too_wide(text: &str, s: CaptionSizes) -> bool {
    // `drawtext` goes by the output's height: in one narrower than the project there is less room.
    let room = (s.width as f64).min(s.out_width as f64 * s.height as f64 / s.out_height as f64);
    let em = PLAIN_SIZE as f64;
    // Most lines are short enough for letters as wide as they are high: no font is read for those.
    text.split('\n')
        .filter(|l| l.chars().count() as f64 * em > room)
        .any(|l| font().is_some_and(|f| f.width(l) * em > room))
}

fn font() -> Option<&'static Widths> {
    static FONT: OnceLock<Option<Widths>> = OnceLock::new();
    let read = || Widths::of(std::fs::read(default_font()).ok()?);
    FONT.get_or_init(read).as_ref()
}

/// How wide a font's letters are: the four tables of a TrueType or OpenType file that say it.
struct Widths {
    data: Vec<u8>,
    /// Where the letters' list (`cmap`) and the widths (`hmtx`) are.
    cmap: usize,
    hmtx: usize,
    /// Glyphs with a width of their own; those after them are as wide as the last.
    own: usize,
    em: f64,
}

impl Widths {
    fn of(data: Vec<u8>) -> Option<Widths> {
        let mut w = Widths {
            data,
            cmap: 0,
            hmtx: 0,
            own: 0,
            em: 0.0,
        };
        // A collection of fonts: the first one, as `drawtext` takes.
        let at = match w.data.get(..4)? {
            b"ttcf" => w.long(12)?,
            _ => 0,
        };
        let tables = w.short(at + 4)?;
        let table = |tag: &[u8; 4]| {
            let mut rows = (0..tables).map(|i| at + 12 + i * 16);
            let row = rows.find(|r| w.data.get(*r..r + 4) == Some(tag))?;
            w.long(row + 8)
        };
        let (head, hhea, hmtx, cmap) = (
            table(b"head")?,
            table(b"hhea")?,
            table(b"hmtx")?,
            table(b"cmap")?,
        );
        let subtables = w.short(cmap + 2)?;
        // Windows' or Unicode's list of letters, the longer kind (12) before the short one (4).
        let lists: Vec<usize> = (0..subtables)
            .filter_map(|i| {
                let row = cmap + 4 + i * 8;
                matches!((w.short(row)?, w.short(row + 2)?), (3, 1 | 10) | (0, _))
                    .then(|| w.long(row + 4))
                    .flatten()
                    .map(|o| cmap + o)
            })
            .collect();
        let of_kind = |k| lists.iter().copied().find(|l| w.short(*l) == Some(k));
        let list = of_kind(12).or_else(|| of_kind(4))?;
        (w.em, w.own) = (w.short(head + 18)? as f64, w.short(hhea + 34)?);
        (w.hmtx, w.cmap) = (hmtx, list);
        (w.em > 0.0 && w.own > 0).then_some(w)
    }

    fn short(&self, at: usize) -> Option<usize> {
        let b = self.data.get(at..at + 2)?;
        Some(u16::from_be_bytes([b[0], b[1]]) as usize)
    }

    fn long(&self, at: usize) -> Option<usize> {
        Some(self.short(at)? << 16 | self.short(at + 2)?)
    }

    /// The glyph of a letter; 0 (the empty box) for one the font does not have.
    fn glyph(&self, c: char) -> Option<usize> {
        let (c, t) = (c as usize, self.cmap);
        if self.short(t)? == 12 {
            let groups = self.long(t + 12)?;
            let group = (0..groups)
                .map(|i| t + 16 + i * 12)
                .find(|g| self.long(g + 4).is_none_or(|end| end >= c))?;
            let first = self.long(group)?;
            return match first <= c {
                true => Some(self.long(group + 8)? + c - first),
                false => None,
            };
        }
        let segs = self.short(t + 6)? / 2;
        let seg = (0..segs).find(|i| self.short(t + 14 + i * 2).is_none_or(|end| end >= c))?;
        let (starts, deltas) = (t + 16 + segs * 2, t + 16 + segs * 4);
        let first = self.short(starts + seg * 2)?;
        if first > c {
            return None;
        }
        let delta = self.short(deltas + seg * 2)?;
        let row = deltas + segs * 2 + seg * 2;
        match self.short(row)? {
            0 => Some((c + delta) & 0xffff),
            offset => match self.short(row + offset + (c - first) * 2)? {
                0 => Some(0),
                g => Some((g + delta) & 0xffff),
            },
        }
    }

    /// The width of a line, in heights of the letters (em).
    fn width(&self, line: &str) -> f64 {
        let of = |c: char| {
            let glyph = self.glyph(c).unwrap_or(0);
            self.short(self.hmtx + glyph.min(self.own - 1) * 4)
        };
        line.chars().filter_map(of).sum::<usize>() as f64 / self.em
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// What Chrome measures of the same lines at 56 px (canvas `measureText`, Malgun Gothic): within a letter's rounding.
    #[test]
    fn a_line_is_as_wide_as_the_browser_says() {
        for (line, wide) in [
            ("Good morning, gypsy", 553.27),
            (
                "The quick brown fox jumps over the lazy dog and runs",
                1406.75,
            ),
            ("안녕하세요 여러분 반갑습니다 오늘은", 955.06),
        ] {
            let w = font().unwrap().width(line) * PLAIN_SIZE as f64;
            assert!((w - wide).abs() < 6.0, "{line}: {w} {wide}");
        }
    }

    #[test]
    fn only_a_line_wider_than_the_picture_wraps() {
        let to = |width, height, out_width, out_height| CaptionSizes {
            width,
            height,
            out_width,
            out_height,
        };
        let line = "The quick brown fox jumps over the lazy dog and runs";
        let wide = to(1920, 1080, 1920, 1080);
        assert!(!too_wide(line, wide));
        assert!(!too_wide(&format!("{line}\n{line}"), wide));
        assert!(too_wide(&format!("{line} {line}"), wide));
        assert!(too_wide(line, to(1080, 1920, 1080, 1920)));
        // Letters are sized by the height, so a narrower output has less room.
        assert!(too_wide(line, to(1920, 1080, 1080, 1920)));
        assert!(!too_wide(line, to(1920, 1080, 640, 360)));
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod letters {
    use super::*;

    /// `drawtext` knows one font; the browser takes the letters it lacks from another.
    #[test]
    fn a_line_with_a_letter_the_font_lacks_is_drawn_by_the_browser() {
        for line in ["Good morning 안녕\n1234 !?", "", " \t\u{a0}"] {
            assert!(!lacks_letters(line), "{line}");
        }
        for line in ["안녕 😀", "Good\nمرحبا"] {
            assert!(lacks_letters(line), "{line}");
        }
        // Apple SD Gothic Neo has ß, but no é.
        assert_eq!(lacks_letters("café"), cfg!(target_os = "macos"));
    }
}
