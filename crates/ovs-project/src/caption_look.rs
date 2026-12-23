//! How captions are drawn: the `look` of a caption track (all its lines) and of one line (over its track's). Port of
//! `CaptionLookSchema` and `lookOf` in `packages/project/src/schema.ts`; the defaults and the drawing itself live in
//! `packages/scene/src/caption.ts`, which the preview and the render share.
use serde::{Deserialize, Serialize};

use crate::schema::{Issues, Schema, is_hex_color, join, present, present_int};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptionPlace {
    Top,
    Middle,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptionAlign {
    Left,
    Center,
    Right,
}

/// How the word being said stands out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptionSpoken {
    None,
    Color,
    Box,
    Size,
}

/// Every field is optional and absent at its default; lengths are project pixels. A caption with no look at all is
/// drawn as it always was; an empty one is a look with every default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CaptionLook {
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub font: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub size: Option<i64>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub weight: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub color: Option<String>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub outline: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub outline_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub background: Option<String>,
    /// In percent.
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub background_opacity: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub shadow: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub place: Option<CaptionPlace>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub dx: Option<i64>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub dy: Option<i64>,
    /// The widest a line gets before it wraps, in percent of the picture.
    #[serde(
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub width: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub align: Option<CaptionAlign>,
    /// How the word being said stands out (it needs the words' times), and its colour or its box's.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub spoken: Option<CaptionSpoken>,
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub spoken_color: Option<String>,
    /// Each word appears when it is said.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub reveal: Option<bool>,
}

impl CaptionLook {
    /// How far from its place's own line the words of a fresh look stand. On a tall picture (9:16) the apps that show it
    /// lay their buttons and the title over its foot, so words at the bottom begin a fifth of the height up, not 8 %.
    /// `freshDy` in `packages/scene/src/caption.ts` is the same.
    pub fn fresh_dy(place: CaptionPlace, width: i64, height: i64) -> i64 {
        if place != CaptionPlace::Bottom || height * 2 < width * 3 {
            return 0;
        }
        -((height as f64 * 0.12).round() as i64)
    }

    /// The look a new caption track gets.
    pub fn fresh(width: i64, height: i64) -> CaptionLook {
        let dy = Self::fresh_dy(CaptionPlace::Bottom, width, height);
        CaptionLook {
            dy: (dy != 0).then_some(dy),
            ..Default::default()
        }
    }

    /// The look a line is drawn with: its own fields over its track's; `None` when neither has a look.
    pub fn of(track: Option<&CaptionLook>, line: Option<&CaptionLook>) -> Option<CaptionLook> {
        let (Some(t), Some(l)) = (track, line) else {
            return track.or(line).cloned();
        };
        let (t, l) = (t.clone(), l.clone());
        Some(CaptionLook {
            font: l.font.or(t.font),
            size: l.size.or(t.size),
            weight: l.weight.or(t.weight),
            color: l.color.or(t.color),
            outline: l.outline.or(t.outline),
            outline_color: l.outline_color.or(t.outline_color),
            background: l.background.or(t.background),
            background_opacity: l.background_opacity.or(t.background_opacity),
            shadow: l.shadow.or(t.shadow),
            place: l.place.or(t.place),
            dx: l.dx.or(t.dx),
            dy: l.dy.or(t.dy),
            width: l.width.or(t.width),
            align: l.align.or(t.align),
            spoken: l.spoken.or(t.spoken),
            spoken_color: l.spoken_color.or(t.spoken_color),
            reveal: l.reveal.or(t.reveal),
        })
    }

    /// Whether it shows which word is said.
    pub fn follows_words(&self) -> bool {
        self.reveal == Some(true) || self.spoken.is_some_and(|s| s != CaptionSpoken::None)
    }
}

impl Schema for CaptionLook {
    fn check(&self, is: &mut Issues, path: &str) {
        let within = [
            ("size", self.size, 8, 400),
            ("weight", self.weight, 100, 900),
            ("outline", self.outline, 0, 40),
            ("backgroundOpacity", self.background_opacity, 0, 100),
            ("dx", self.dx, -8000, 8000),
            ("dy", self.dy, -8000, 8000),
            ("width", self.width, 10, 100),
        ];
        for (name, v, min, max) in within {
            let Some(v) = v else { continue };
            let p = join(path, name);
            is.check(
                v >= min,
                &p,
                &format!("Number must be greater than or equal to {min}"),
            );
            is.check(
                v <= max,
                &p,
                &format!("Number must be less than or equal to {max}"),
            );
        }
        let colors = [
            ("color", &self.color),
            ("outlineColor", &self.outline_color),
            ("background", &self.background),
            ("spokenColor", &self.spoken_color),
        ];
        for (name, c) in colors {
            if let Some(c) = c {
                is.check(is_hex_color(c), &join(path, name), "a colour is #rrggbb");
            }
        }
        if let Some(f) = &self.font {
            // JS string length, as zod counts it.
            let named = (1..=80).contains(&f.encode_utf16().count())
                && !f.contains(['"', '\'', '\\', ';', '{', '}', '<', '>']);
            is.check(
                named,
                &join(path, "font"),
                "a font is the name of a font family",
            );
        }
    }
}
