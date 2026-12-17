//! Serde mirror of `packages/project/src/schema.ts`.
//!
//! Field names are camelCase on the wire. Like zod's default `z.object`, unknown keys are dropped (none of the
//! TS schemas is `.strict()` or `.passthrough()`); the free-form records `SceneItem::props` and `Asset::meta`
//! keep everything. Nullable fields (`.nullable()`) must be present (`null` allowed); optional ones
//! (`.optional()`) may be absent and stay absent. f64 fields serialize integral values as integers (`1`, not
//! `1.0`), as JS does. Constraints serde cannot express (`.int().min()`, id pattern, `out > in`, ...) are
//! checked by [`Schema::validate`]; [`parse_json`] does both, like `Schema.parse`.
use indexmap::IndexMap;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::SchemaError;
use crate::ids::{ID_MESSAGE, new_id, validate_id};

/// Number (de)serializers shared by the schema and op types.
pub(crate) mod num {
    use serde::de::{self, Visitor};
    use serde::{Deserializer, Serializer};

    const MAX_SAFE: f64 = 9_007_199_254_740_992.0;

    /// JS-style number output: integral values print without a fraction.
    pub fn ser<S: Serializer>(v: &f64, s: S) -> Result<S::Ok, S::Error> {
        if v.is_finite() && v.fract() == 0.0 && v.abs() < MAX_SAFE {
            s.serialize_i64(*v as i64)
        } else {
            s.serialize_f64(*v)
        }
    }

    pub fn ser_opt<S: Serializer>(v: &Option<f64>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(x) => ser(x, s),
            None => s.serialize_none(),
        }
    }

    /// `z.number().int()`: any integral number, including `5.0`.
    pub fn de_int<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
        struct IntVisitor;
        impl Visitor<'_> for IntVisitor {
            type Value = i64;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an integer")
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<i64, E> {
                Ok(v)
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<i64, E> {
                i64::try_from(v).map_err(|_| E::custom("integer out of range"))
            }
            fn visit_f64<E: de::Error>(self, v: f64) -> Result<i64, E> {
                if v.is_finite() && v.fract() == 0.0 && v.abs() < MAX_SAFE {
                    Ok(v as i64)
                } else {
                    Err(E::custom(format!("expected an integer, got {v}")))
                }
            }
        }
        d.deserialize_any(IntVisitor)
    }
}

/// Collects zod-style issues (`path: message`).
#[derive(Default)]
pub struct Issues(Vec<String>);

impl Issues {
    /// The collected `path: message` lines.
    pub fn messages(&self) -> &[String] {
        &self.0
    }
    pub(crate) fn check(&mut self, ok: bool, path: &str, message: &str) {
        if !ok {
            let p = if path.is_empty() { "(root)" } else { path };
            self.0.push(format!("{p}: {message}"));
        }
    }
    fn id(&mut self, id: &str, path: &str) {
        self.check(validate_id(id), path, ID_MESSAGE);
    }
    fn min(&mut self, v: i64, min: i64, path: &str) {
        self.check(
            v >= min,
            path,
            &format!("Number must be greater than or equal to {min}"),
        );
    }
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{path}.{key}")
    }
}

/// A schema type: serde shape plus the zod refinements serde cannot express.
pub trait Schema: DeserializeOwned {
    /// Adds every constraint violation under `path` to `issues`.
    fn check(&self, issues: &mut Issues, path: &str);

    fn validate(&self) -> Result<(), SchemaError> {
        let mut issues = Issues::default();
        self.check(&mut issues, "");
        if issues.0.is_empty() {
            Ok(())
        } else {
            Err(SchemaError(issues.0.join("; ")))
        }
    }
}

/// `Schema.parse`: deserialize (dropping unknown keys) and validate.
pub fn parse_json<T: Schema>(value: Value) -> Result<T, SchemaError> {
    let t: T = serde_json::from_value(value).map_err(|e| SchemaError(format!("(root): {e}")))?;
    t.validate()?;
    Ok(t)
}

// --- Transform -----------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    #[serde(serialize_with = "num::ser")]
    pub x: f64,
    #[serde(serialize_with = "num::ser")]
    pub y: f64,
    #[serde(serialize_with = "num::ser")]
    pub scale: f64,
    #[serde(serialize_with = "num::ser")]
    pub rotation: f64,
    /// 0..=1
    #[serde(serialize_with = "num::ser")]
    pub opacity: f64,
}

pub const DEFAULT_TRANSFORM: Transform = Transform {
    x: 0.0,
    y: 0.0,
    scale: 1.0,
    rotation: 0.0,
    opacity: 1.0,
};

impl Schema for Transform {
    fn check(&self, is: &mut Issues, path: &str) {
        is.check(
            self.opacity >= 0.0,
            &join(path, "opacity"),
            "Number must be greater than or equal to 0",
        );
        is.check(
            self.opacity <= 1.0,
            &join(path, "opacity"),
            "Number must be less than or equal to 1",
        );
    }
}

// --- Items ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipItem {
    pub id: String,
    #[serde(deserialize_with = "num::de_int")]
    pub start: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub version: i64,
    pub asset: String,
    /// Source in-point (frames), the `in` field.
    #[serde(rename = "in", deserialize_with = "num::de_int")]
    pub r#in: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub out: i64,
    #[serde(serialize_with = "num::ser")]
    pub volume_db: f64,
    pub transform: Transform,
    /// A mask asset applied to the picture (VFX spec).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub mask: Option<Mask>,
    /// `Some(false)`: the clip's sound is left out (absent = on).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub audio: Option<bool>,
    /// The item this one was made as a copy of (Subject on top), shown as a pair.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub linked_to: Option<String>,
}

/// A clip's mask: a mask asset (white = keep) and how it is applied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mask {
    pub asset: String,
    pub invert: bool,
    /// Edge softening in pixels, 0..=50.
    #[serde(serialize_with = "num::ser")]
    pub feather: f64,
    /// Grow (+) or shrink (−) in pixels, -20..=20.
    #[serde(serialize_with = "num::ser")]
    pub grow: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneItem {
    pub id: String,
    #[serde(deserialize_with = "num::de_int")]
    pub start: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub version: i64,
    pub src: String,
    /// Frames into the scene the item starts at, the `in` field (absent = 0, its beginning): a trimmed or split
    /// scene keeps its place in the scene.
    #[serde(
        rename = "in",
        default,
        skip_serializing_if = "is_zero",
        deserialize_with = "num::de_int"
    )]
    pub r#in: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub duration: i64,
    pub props: Map<String, Value>,
    pub transform: Transform,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

/// zod `.optional()` (not `.nullable()`): absent -> None via `default`, but an explicit `null` is rejected.
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

fn default_style() -> String {
    "default".to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptionItem {
    pub id: String,
    #[serde(deserialize_with = "num::de_int")]
    pub start: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub version: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub duration: i64,
    pub text: String,
    #[serde(default = "default_style")]
    pub style: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SequenceItem {
    pub id: String,
    #[serde(deserialize_with = "num::de_int")]
    pub start: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub version: i64,
    /// Id of the nested sequence.
    pub sequence: String,
    #[serde(rename = "in", deserialize_with = "num::de_int")]
    pub r#in: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub out: i64,
}

/// A rectangle of the frame in project pixels (top left = 0, 0); `w` and `h` at least 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BlurRegion {
    #[serde(serialize_with = "num::ser")]
    pub x: f64,
    #[serde(serialize_with = "num::ser")]
    pub y: f64,
    #[serde(serialize_with = "num::ser")]
    pub w: f64,
    #[serde(serialize_with = "num::ser")]
    pub h: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BlurKind {
    Blur,
    Pixelate,
}

impl BlurKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BlurKind::Blur => "blur",
            BlurKind::Pixelate => "pixelate",
        }
    }
}

/// Blurs or pixelates a rectangle of what is beneath it in the picture, for its time range (video tracks only).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlurItem {
    pub id: String,
    #[serde(deserialize_with = "num::de_int")]
    pub start: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub version: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub duration: i64,
    pub region: BlurRegion,
    pub kind: BlurKind,
    /// Blur radius or block size in project pixels, 1..=100.
    #[serde(serialize_with = "num::ser")]
    pub strength: f64,
}

/// A timeline item, tagged by `type`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Item {
    Clip(ClipItem),
    Scene(SceneItem),
    Caption(CaptionItem),
    Sequence(SequenceItem),
    Blur(BlurItem),
}

impl Item {
    pub fn id(&self) -> &str {
        match self {
            Item::Clip(i) => &i.id,
            Item::Scene(i) => &i.id,
            Item::Caption(i) => &i.id,
            Item::Sequence(i) => &i.id,
            Item::Blur(i) => &i.id,
        }
    }
    pub fn set_id(&mut self, id: String) {
        match self {
            Item::Clip(i) => i.id = id,
            Item::Scene(i) => i.id = id,
            Item::Caption(i) => i.id = id,
            Item::Sequence(i) => i.id = id,
            Item::Blur(i) => i.id = id,
        }
    }
    pub fn start(&self) -> i64 {
        match self {
            Item::Clip(i) => i.start,
            Item::Scene(i) => i.start,
            Item::Caption(i) => i.start,
            Item::Sequence(i) => i.start,
            Item::Blur(i) => i.start,
        }
    }
    pub fn set_start(&mut self, start: i64) {
        match self {
            Item::Clip(i) => i.start = start,
            Item::Scene(i) => i.start = start,
            Item::Caption(i) => i.start = start,
            Item::Sequence(i) => i.start = start,
            Item::Blur(i) => i.start = start,
        }
    }
    pub fn version(&self) -> i64 {
        match self {
            Item::Clip(i) => i.version,
            Item::Scene(i) => i.version,
            Item::Caption(i) => i.version,
            Item::Sequence(i) => i.version,
            Item::Blur(i) => i.version,
        }
    }
    pub fn set_version(&mut self, version: i64) {
        match self {
            Item::Clip(i) => i.version = version,
            Item::Scene(i) => i.version = version,
            Item::Caption(i) => i.version = version,
            Item::Sequence(i) => i.version = version,
            Item::Blur(i) => i.version = version,
        }
    }
    /// The `type` tag: `clip`, `scene`, `caption` or `sequence`.
    pub fn type_name(&self) -> &'static str {
        match self {
            Item::Clip(_) => "clip",
            Item::Scene(_) => "scene",
            Item::Caption(_) => "caption",
            Item::Sequence(_) => "sequence",
            Item::Blur(_) => "blur",
        }
    }
    /// TS `itemEnd`: first frame after the item.
    pub fn end(&self) -> i64 {
        match self {
            Item::Clip(i) => i.start + (i.out - i.r#in),
            Item::Sequence(i) => i.start + (i.out - i.r#in),
            Item::Scene(i) => i.start + i.duration,
            Item::Caption(i) => i.start + i.duration,
            Item::Blur(i) => i.start + i.duration,
        }
    }
}

impl Schema for Item {
    fn check(&self, is: &mut Issues, path: &str) {
        is.id(self.id(), &join(path, "id"));
        is.min(self.start(), 0, &join(path, "start"));
        is.min(self.version(), 1, &join(path, "version"));
        match self {
            Item::Clip(c) => {
                c.transform.check(is, &join(path, "transform"));
                if let Some(m) = &c.mask {
                    let p = join(path, "mask");
                    is.check(
                        m.feather >= 0.0,
                        &join(&p, "feather"),
                        "Number must be greater than or equal to 0",
                    );
                    is.check(
                        m.feather <= 50.0,
                        &join(&p, "feather"),
                        "Number must be less than or equal to 50",
                    );
                    is.check(
                        m.grow >= -20.0,
                        &join(&p, "grow"),
                        "Number must be greater than or equal to -20",
                    );
                    is.check(
                        m.grow <= 20.0,
                        &join(&p, "grow"),
                        "Number must be less than or equal to 20",
                    );
                }
                is.check(
                    c.out > c.r#in,
                    &join(path, "out"),
                    "clip out must be greater than in",
                );
            }
            Item::Scene(s) => {
                is.min(s.r#in, 0, &join(path, "in"));
                is.min(s.duration, 1, &join(path, "duration"));
                s.transform.check(is, &join(path, "transform"));
            }
            Item::Caption(c) => is.min(c.duration, 1, &join(path, "duration")),
            Item::Sequence(s) => is.check(
                s.out > s.r#in,
                &join(path, "out"),
                "sequence out must be greater than in",
            ),
            Item::Blur(b) => {
                is.min(b.duration, 1, &join(path, "duration"));
                let r = join(path, "region");
                for (v, k) in [(b.region.w, "w"), (b.region.h, "h")] {
                    is.check(
                        v >= 1.0,
                        &join(&r, k),
                        "Number must be greater than or equal to 1",
                    );
                }
                is.check(
                    b.strength >= 1.0,
                    &join(path, "strength"),
                    "Number must be greater than or equal to 1",
                );
                is.check(
                    b.strength <= 100.0,
                    &join(path, "strength"),
                    "Number must be less than or equal to 100",
                );
            }
        }
    }
}

// --- Track / Marker / Comment / Sequence ---------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackKind {
    Video,
    Audio,
    Caption,
}

impl TrackKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TrackKind::Video => "video",
            TrackKind::Audio => "audio",
            TrackKind::Caption => "caption",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub kind: TrackKind,
    pub name: String,
    pub muted: bool,
    /// Sorted by `start`, never overlapping (kept so by the ops).
    pub items: Vec<Item>,
}

impl Schema for Track {
    fn check(&self, is: &mut Issues, path: &str) {
        is.id(&self.id, &join(path, "id"));
        for (i, it) in self.items.iter().enumerate() {
            it.check(is, &join(path, &format!("items.{i}")));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MarkerKind {
    Marker,
    Chapter,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub id: String,
    #[serde(deserialize_with = "num::de_int")]
    pub at: i64,
    pub label: String,
    pub kind: MarkerKind,
}

impl Schema for Marker {
    fn check(&self, is: &mut Issues, path: &str) {
        is.id(&self.id, &join(path, "id"));
        is.min(self.at, 0, &join(path, "at"));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Region {
    #[serde(serialize_with = "num::ser")]
    pub x: f64,
    #[serde(serialize_with = "num::ser")]
    pub y: f64,
    #[serde(serialize_with = "num::ser")]
    pub w: f64,
    #[serde(serialize_with = "num::ser")]
    pub h: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommentStatus {
    Pending,
    Sent,
    Resolved,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub id: String,
    #[serde(deserialize_with = "num::de_int")]
    pub at: i64,
    #[serde(deserialize_with = "Option::deserialize")]
    pub region: Option<Region>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub drawing: Option<String>,
    pub item_ids: Vec<String>,
    pub text: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub screenshot: Option<String>,
    pub author: String,
    pub status: CommentStatus,
    #[serde(deserialize_with = "Option::deserialize")]
    pub resolution: Option<String>,
    pub created_at: String,
}

impl Schema for Comment {
    fn check(&self, is: &mut Issues, path: &str) {
        is.id(&self.id, &join(path, "id"));
        is.min(self.at, 0, &join(path, "at"));
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sequence {
    pub id: String,
    pub name: String,
    pub tracks: Vec<Track>,
    pub markers: Vec<Marker>,
    pub comments: Vec<Comment>,
}

impl Schema for Sequence {
    fn check(&self, is: &mut Issues, path: &str) {
        is.id(&self.id, &join(path, "id"));
        for (i, t) in self.tracks.iter().enumerate() {
            t.check(is, &join(path, &format!("tracks.{i}")));
        }
        for (i, m) in self.markers.iter().enumerate() {
            m.check(is, &join(path, &format!("markers.{i}")));
        }
        for (i, c) in self.comments.iter().enumerate() {
            c.check(is, &join(path, &format!("comments.{i}")));
        }
    }
}

// --- Asset / Project -----------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AssetKind {
    Video,
    Audio,
    Image,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub id: String,
    pub path: String,
    pub kind: AssetKind,
    #[serde(deserialize_with = "num::de_int")]
    pub duration_frames: i64,
    #[serde(
        serialize_with = "num::ser_opt",
        deserialize_with = "Option::deserialize"
    )]
    pub src_fps: Option<f64>,
    #[serde(
        serialize_with = "num::ser_opt",
        deserialize_with = "Option::deserialize"
    )]
    pub width: Option<f64>,
    #[serde(
        serialize_with = "num::ser_opt",
        deserialize_with = "Option::deserialize"
    )]
    pub height: Option<f64>,
    pub has_audio: bool,
    pub vfr: bool,
    #[serde(deserialize_with = "Option::deserialize")]
    pub proxy: Option<String>,
    /// Optional (absent, not null, when unknown).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub missing: Option<bool>,
    pub meta: Map<String, Value>,
    /// `"mask"` for a mask asset (VFX spec).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub role: Option<String>,
    /// A mask asset's source asset.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub of: Option<String>,
    /// The source seconds a mask asset covers.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present",
        serialize_with = "num::ser_opt"
    )]
    pub mask_from_sec: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present",
        serialize_with = "num::ser_opt"
    )]
    pub mask_to_sec: Option<f64>,
    /// The picture carries transparency (VP9 alpha, PNG with alpha, ProRes 4444).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub alpha: Option<bool>,
}

impl Schema for Asset {
    fn check(&self, is: &mut Issues, path: &str) {
        is.id(&self.id, &join(path, "id"));
        is.min(self.duration_frames, 0, &join(path, "durationFrames"));
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(serialize_with = "num::ser")]
    pub loudness_lufs: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    /// Always 1.
    #[serde(deserialize_with = "num::de_int")]
    pub schema: i64,
    pub id: String,
    pub name: String,
    #[serde(serialize_with = "num::ser")]
    pub fps: f64,
    #[serde(deserialize_with = "num::de_int")]
    pub width: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub height: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub sample_rate: i64,
    pub main_sequence: String,
    pub sequence_ids: Vec<String>,
    pub assets: IndexMap<String, Asset>,
    pub settings: Settings,
    /// Look id -> the version, family version and variants this project uses it with. Absent on projects made
    /// before looks were pinned, and written only when non-empty, so those save byte-identical.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub look_pins: IndexMap<String, LookPin>,
    /// Technique id -> the version and the models (with family version and variants) this project runs it with.
    /// Written only when non-empty, like `look_pins`.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub technique_pins: IndexMap<String, TechniquePin>,
    /// The one style this project pins, at one version. Written only when set, like the other pins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style_pin: Option<StylePin>,
}

/// The style a project is made in, at the version it was pinned (`stylePin`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StylePin {
    pub id: String,
    pub version: u32,
}

impl Schema for StylePin {
    fn check(&self, is: &mut Issues, path: &str) {
        is.check(
            !self.id.is_empty(),
            &join(path, "id"),
            "String must contain at least 1 character(s)",
        );
        is.check(
            self.version >= 1,
            &join(path, "version"),
            "Number must be greater than or equal to 1",
        );
    }
}

/// What a project pinned of a look the first time it used it (`lookPins[lookId]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LookPin {
    #[serde(deserialize_with = "num::de_int")]
    pub version: i64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub family_version: Option<String>,
    /// Part -> variant the family ran with.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub variants: Option<IndexMap<String, String>>,
}

impl Schema for LookPin {
    fn check(&self, is: &mut Issues, path: &str) {
        is.min(self.version, 1, &join(path, "version"));
    }
}

/// What a project pinned of a technique (`techniquePins[techniqueId]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TechniquePin {
    #[serde(deserialize_with = "num::de_int")]
    pub version: i64,
    /// Model id -> what it ran with.
    pub models: IndexMap<String, TechniqueModelPin>,
}

/// One model of a pinned technique: its family version and variants (both optional).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TechniqueModelPin {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub family_version: Option<String>,
    /// Part -> variant.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub variants: Option<IndexMap<String, String>>,
}

impl Schema for TechniquePin {
    fn check(&self, is: &mut Issues, path: &str) {
        is.min(self.version, 1, &join(path, "version"));
    }
}

impl Schema for Project {
    fn check(&self, is: &mut Issues, path: &str) {
        is.check(
            self.schema == 1,
            &join(path, "schema"),
            "Invalid literal value, expected 1",
        );
        is.id(&self.id, &join(path, "id"));
        is.check(
            self.fps > 0.0,
            &join(path, "fps"),
            "Number must be greater than 0",
        );
        is.min(self.width, 1, &join(path, "width"));
        is.min(self.height, 1, &join(path, "height"));
        is.min(self.sample_rate, 1, &join(path, "sampleRate"));
        is.id(&self.main_sequence, &join(path, "mainSequence"));
        for (i, id) in self.sequence_ids.iter().enumerate() {
            is.id(id, &join(path, &format!("sequenceIds.{i}")));
        }
        for (k, a) in &self.assets {
            a.check(is, &join(path, &format!("assets.{k}")));
        }
        for (k, p) in &self.look_pins {
            p.check(is, &join(path, &format!("lookPins.{k}")));
        }
        for (k, p) in &self.technique_pins {
            p.check(is, &join(path, &format!("techniquePins.{k}")));
        }
        if let Some(p) = &self.style_pin {
            p.check(is, &join(path, "stylePin"));
        }
    }
}

// --- createProject -------------------------------------------------------------------------------------

/// Overrides for [`create_project`]; unset fields take the defaults (30 fps, 1920x1080).
#[derive(Debug, Clone, Copy, Default)]
pub struct CreateProjectOpts {
    pub fps: Option<f64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
}

/// A new project with one sequence ("Main") holding V1, A1 and CC tracks.
pub fn create_project(name: &str, opts: CreateProjectOpts) -> (Project, Sequence) {
    let track = |kind: TrackKind, name: &str| Track {
        id: new_id("t"),
        kind,
        name: name.to_string(),
        muted: false,
        items: vec![],
    };
    let sequence = Sequence {
        id: new_id("q"),
        name: "Main".to_string(),
        tracks: vec![
            track(TrackKind::Video, "V1"),
            track(TrackKind::Audio, "A1"),
            track(TrackKind::Caption, "CC"),
        ],
        markers: vec![],
        comments: vec![],
    };
    let project = Project {
        schema: 1,
        id: new_id("p"),
        name: name.to_string(),
        fps: opts.fps.unwrap_or(30.0),
        width: opts.width.unwrap_or(1920),
        height: opts.height.unwrap_or(1080),
        sample_rate: 48000,
        main_sequence: sequence.id.clone(),
        sequence_ids: vec![sequence.id.clone()],
        assets: IndexMap::new(),
        settings: Settings {
            loudness_lufs: -14.0,
        },
        look_pins: IndexMap::new(),
        technique_pins: IndexMap::new(),
        style_pin: None,
    };
    (project, sequence)
}
