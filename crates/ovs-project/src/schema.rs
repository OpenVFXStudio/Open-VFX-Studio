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

use crate::caption_look::CaptionLook;
use crate::caption_words::{CaptionWord, words_issue};
use crate::cuts::Transition;
use crate::error::SchemaError;
use crate::grade::{CURVE_POINTS_MAX, CurvePoint, WHEEL_KEYS, is_lut_path};
use crate::ids::{ID_MESSAGE, new_id, validate_id};
use crate::keys::{Key, Keyed};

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
    pub(crate) fn id(&mut self, id: &str, path: &str) {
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

pub(crate) fn join(path: &str, key: &str) -> String {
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

/// How a layer is mixed over what is below it: only modes that are exact with transparency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Blend {
    Normal,
    Add,
    Screen,
    Multiply,
}

/// A transform. Every number may be keyframed (a plain number or `{ "keys": [...] }`); the optional fields are
/// absent unless set, so a project that uses none is written as before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transform {
    pub x: Keyed,
    pub y: Keyed,
    pub scale: Keyed,
    pub rotation: Keyed,
    /// 0..=1
    pub opacity: Keyed,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub scale_x: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub scale_y: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub crop_left: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub crop_right: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub crop_top: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub crop_bottom: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub anchor_x: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub anchor_y: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub flip_x: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub flip_y: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub blend: Option<Blend>,
}

impl Transform {
    /// A transform of plain numbers and none of the optional fields.
    pub fn plain(x: f64, y: f64, scale: f64, rotation: f64, opacity: f64) -> Self {
        Transform {
            x: Keyed::Num(x),
            y: Keyed::Num(y),
            scale: Keyed::Num(scale),
            rotation: Keyed::Num(rotation),
            opacity: Keyed::Num(opacity),
            scale_x: None,
            scale_y: None,
            crop_left: None,
            crop_right: None,
            crop_top: None,
            crop_bottom: None,
            anchor_x: None,
            anchor_y: None,
            flip_x: None,
            flip_y: None,
            blend: None,
        }
    }
}

pub const DEFAULT_TRANSFORM: Transform = Transform {
    x: Keyed::Num(0.0),
    y: Keyed::Num(0.0),
    scale: Keyed::Num(1.0),
    rotation: Keyed::Num(0.0),
    opacity: Keyed::Num(1.0),
    scale_x: None,
    scale_y: None,
    crop_left: None,
    crop_right: None,
    crop_top: None,
    crop_bottom: None,
    anchor_x: None,
    anchor_y: None,
    flip_x: None,
    flip_y: None,
    blend: None,
};

impl Schema for Transform {
    fn check(&self, is: &mut Issues, path: &str) {
        self.x.check(is, &join(path, "x"), None, None);
        self.y.check(is, &join(path, "y"), None, None);
        self.scale.check(is, &join(path, "scale"), None, None);
        self.rotation.check(is, &join(path, "rotation"), None, None);
        self.opacity
            .check(is, &join(path, "opacity"), Some(0.0), Some(1.0));
        let free = [
            ("scaleX", &self.scale_x),
            ("scaleY", &self.scale_y),
            ("anchorX", &self.anchor_x),
            ("anchorY", &self.anchor_y),
        ];
        for (name, k) in free {
            if let Some(k) = k {
                k.check(is, &join(path, name), None, None);
            }
        }
        let crops = [
            ("cropLeft", &self.crop_left),
            ("cropRight", &self.crop_right),
            ("cropTop", &self.crop_top),
            ("cropBottom", &self.crop_bottom),
        ];
        for (name, k) in crops {
            if let Some(k) = k {
                k.check(is, &join(path, name), Some(0.0), Some(1.0));
            }
        }
    }
}

/// A clip's colour grade: exposure in stops (-3..=3), the others -1..=1 with 0 neutral; then the wheels (lift, gamma,
/// gain per channel, -1..=1), the curves and a LUT with its strength (0..=1, all of it when absent), all optional
/// ([`crate::grade`]).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Color {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub exposure: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub contrast: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub saturation: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub temperature: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub vibrance: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub lift_r: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub lift_g: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub lift_b: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub gamma_r: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub gamma_g: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub gamma_b: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub gain_r: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub gain_g: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub gain_b: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub curve: Option<Vec<CurvePoint>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub curve_r: Option<Vec<CurvePoint>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub curve_g: Option<Vec<CurvePoint>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub curve_b: Option<Vec<CurvePoint>>,
    /// The project path of a `.cube` file (`luts/<name>.cube`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub lut: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub lut_strength: Option<Keyed>,
    /// The one colour (`#rrggbb`) near which the block changes the picture ([`crate::pick`]); absent: all of it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub pick: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub pick_range: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub pick_edge: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub pick_invert: Option<bool>,
}

impl Color {
    /// The wheel numbers in the order of [`crate::grade::WHEEL_KEYS`].
    pub fn wheels(&self) -> [&Option<Keyed>; 9] {
        [
            &self.lift_r,
            &self.lift_g,
            &self.lift_b,
            &self.gamma_r,
            &self.gamma_g,
            &self.gamma_b,
            &self.gain_r,
            &self.gain_g,
            &self.gain_b,
        ]
    }

    /// The curves by name: for all channels, then red, green, blue.
    pub fn curves(&self) -> [(&'static str, &Option<Vec<CurvePoint>>); 4] {
        [
            ("curve", &self.curve),
            ("curveR", &self.curve_r),
            ("curveG", &self.curve_g),
            ("curveB", &self.curve_b),
        ]
    }

    /// Whether the block uses a wheel, a curve or a LUT (at any value).
    pub fn has_grade(&self) -> bool {
        self.lut.is_some()
            || self.wheels().iter().any(|w| w.is_some())
            || self.curves().iter().any(|(_, c)| c.is_some())
    }

    /// Whether the block says anything of the one colour it is kept to.
    pub fn has_pick(&self) -> bool {
        self.pick.is_some()
            || self.pick_range.is_some()
            || self.pick_edge.is_some()
            || self.pick_invert.is_some()
    }
}

impl Schema for Color {
    fn check(&self, is: &mut Issues, path: &str) {
        if let Some(k) = &self.exposure {
            k.check(is, &join(path, "exposure"), Some(-3.0), Some(3.0));
        }
        let unit = [
            ("contrast", &self.contrast),
            ("saturation", &self.saturation),
            ("temperature", &self.temperature),
            ("vibrance", &self.vibrance),
        ];
        for (name, k) in unit {
            if let Some(k) = k {
                k.check(is, &join(path, name), Some(-1.0), Some(1.0));
            }
        }
        for (name, k) in WHEEL_KEYS.iter().zip(self.wheels()) {
            if let Some(k) = k {
                k.check(is, &join(path, name), Some(-1.0), Some(1.0));
            }
        }
        for (name, points) in self.curves() {
            let Some(p) = points else { continue };
            let at = join(path, name);
            is.check(
                (2..=CURVE_POINTS_MAX).contains(&p.len()),
                &at,
                "a curve has 2 to 16 points",
            );
            is.check(
                p.iter().flatten().all(|v| (0.0..=1.0).contains(v)),
                &at,
                "curve points lie in 0..1",
            );
            is.check(
                p.windows(2).all(|w| w[1][0] > w[0][0]),
                &at,
                "curve points go from left to right",
            );
        }
        if let Some(l) = &self.lut {
            is.check(
                is_lut_path(l),
                &join(path, "lut"),
                "a LUT is a .cube file in luts/",
            );
        }
        if let Some(k) = &self.lut_strength {
            k.check(is, &join(path, "lutStrength"), Some(0.0), Some(1.0));
        }
        if let Some(c) = &self.pick {
            is.check(is_hex_color(c), &join(path, "pick"), "a colour is #rrggbb");
        }
        for (name, k) in [
            ("pickRange", &self.pick_range),
            ("pickEdge", &self.pick_edge),
        ] {
            if let Some(k) = k {
                k.check(is, &join(path, name), Some(0.0), Some(1.0));
            }
        }
    }
}

/// The built-in transform presets of a clip's effects list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PresetKind {
    Shake,
    ZoomPunch,
    PushIn,
    Flash,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetSettings {
    #[serde(deserialize_with = "num::de_int")]
    pub at: i64,
    /// At least 1.
    #[serde(deserialize_with = "num::de_int")]
    pub length: i64,
    #[serde(serialize_with = "num::ser")]
    pub strength: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present",
        serialize_with = "num::ser_opt"
    )]
    pub speed: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub seed: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub color: Option<String>,
}

/// `wash` is a colour fade over the picture (the flash). Empty key lists are accepted, as the TS schema accepts
/// them (`keyedSchema` wants one key, a channel's plain key array does not).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Channels {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub x: Option<Vec<Key>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub y: Option<Vec<Key>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub scale: Option<Vec<Key>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub wash: Option<Vec<Key>>,
}

/// A preset in a clip's effects list; it writes its keys into its own channels, never into the clip's own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PresetEffect {
    pub id: String,
    pub effect: PresetKind,
    pub on: bool,
    pub settings: PresetSettings,
    pub channels: Channels,
}

impl Schema for PresetEffect {
    fn check(&self, is: &mut Issues, path: &str) {
        is.id(&self.id, &join(path, "id"));
        let st = join(path, "settings");
        is.min(self.settings.length, 1, &join(&st, "length"));
        if let Some(c) = &self.settings.color {
            is.check(is_hex_color(c), &join(&st, "color"), "Invalid");
        }
        let ch = join(path, "channels");
        let lists = [
            ("x", &self.channels.x),
            ("y", &self.channels.y),
            ("scale", &self.channels.scale),
            ("wash", &self.channels.wash),
        ];
        for (name, keys) in lists {
            let Some(keys) = keys else { continue };
            let p = join(&ch, name);
            for (i, k) in keys.iter().enumerate().skip(1) {
                is.check(
                    k.f > keys[i - 1].f,
                    &join(&p, &i.to_string()),
                    "keys must have strictly increasing frames",
                );
            }
        }
    }
}

/// A page effect's setting on a clip (stage 3): a toggle (flag), a colour or choice (text) or a number (keys in source
/// frames, as every clip key). The page's header says which; a setting absent from the clip takes the header's
/// default. TS `SettingValueSchema`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SettingValue {
    Flag(bool),
    Text(String),
    Num(Keyed),
}

/// An HTML effect page on a clip (stage 3): `effect` is its project path under `effects/` (a file or a folder), so it
/// always contains `/`; an entry whose `effect` has none is no page (and, not being a preset either, is refused).
/// `settings` keeps the order it was written in. TS `PageEffectSchema`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PageEffect {
    pub id: String,
    #[serde(deserialize_with = "page_path")]
    pub effect: String,
    pub on: bool,
    pub settings: IndexMap<String, SettingValue>,
}

fn page_path<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let p = String::deserialize(d)?;
    if p.contains('/') {
        Ok(p)
    } else {
        Err(serde::de::Error::custom(format!(
            "{p:?} is neither a preset nor a project path of an effect page"
        )))
    }
}

/// Names a JavaScript object takes for its own: a page's props must not set its prototype.
const RESERVED_SETTING_NAMES: [&str; 3] = ["__proto__", "constructor", "prototype"];

/// Why `name` cannot name a page effect's setting, or `None`: a GLSL-safe identifier of 1-40 characters, not
/// starting `ovs_` (the runtime's own) and none of `__proto__`, `constructor`, `prototype` (props are a plain
/// object in the page). TS `settingName` in `schema.ts`.
pub fn setting_name_issue(name: &str) -> Option<&'static str> {
    let mut chars = name.chars();
    let ident = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.len() <= 40;
    if !ident {
        Some("setting names are 1-40 characters of A-Z a-z 0-9 _ and do not start with a digit")
    } else if name.starts_with("ovs_") {
        Some("setting names starting ovs_ are reserved")
    } else if RESERVED_SETTING_NAMES.contains(&name) {
        Some("setting names __proto__, constructor and prototype are reserved")
    } else {
        None
    }
}

/// True when `p` is the project path of an effect page: one level under `effects/`, a file (`effects/<name>.html`) or
/// a folder (`effects/<name>`, whose `index.html` is the page; never named by that `index.html`), with no `..`, `\`,
/// `:` or control character anywhere, not `.` or empty, not ending in a dot or a space (Windows would drop them and
/// name another file), and not a Windows device name (`con`, `prn`, `aux`, `nul`, `com1`-`com9`, `lpt1`-`lpt9`, any
/// case, with or without an extension). The catalog, the preview and the render's page files take the same paths. TS
/// `isEffectPath` in `schema.ts`.
pub fn is_effect_path(p: &str) -> bool {
    let Some(rest) = p.strip_prefix("effects/") else {
        return false;
    };
    !rest.contains('/')
        && !p.contains("..")
        && !p.contains(['\\', ':'])
        && !p.chars().any(char::is_control)
        && rest.split('/').all(|part| {
            !part.is_empty() && part != "." && !part.ends_with(['.', ' ']) && !is_device_name(part)
        })
}

/// True when Windows takes file name `part` for a device: `con`, `prn`, `aux`, `nul`, `com1`-`com9` or `lpt1`-`lpt9`
/// (any case) before its first dot, so `nul.html` and `CON` alike.
pub fn is_device_name(part: &str) -> bool {
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

/// The refusal of [`is_effect_path`].
pub const EFFECT_PATH_MESSAGE: &str = "an effect page is one level under effects/: effects/<name>.html, or effects/<name> for a folder whose index.html is the page (no deeper path, not the folder's index.html); without .., \\, :, control characters, a name ending in a dot or space, or a Windows device name (con, prn, aux, nul, com1-9, lpt1-9)";

impl Schema for PageEffect {
    fn check(&self, is: &mut Issues, path: &str) {
        is.id(&self.id, &join(path, "id"));
        is.check(
            is_effect_path(&self.effect),
            &join(path, "effect"),
            EFFECT_PATH_MESSAGE,
        );
        let st = join(path, "settings");
        for (name, v) in &self.settings {
            let p = join(&st, name);
            if let Some(m) = setting_name_issue(name) {
                is.check(false, &p, m);
            }
            if let SettingValue::Num(k) = v {
                k.check(is, &p, None, None);
            }
        }
    }
}

/// One entry of a clip's effects list: a built-in preset or an effect page. A preset is tried first (its `effect` is
/// one of [`PresetKind`]); a page's `effect` is a project path. TS `ClipEffectSchema`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ClipEffect {
    Preset(PresetEffect),
    Page(PageEffect),
}

impl ClipEffect {
    pub fn id(&self) -> &str {
        match self {
            ClipEffect::Preset(e) => &e.id,
            ClipEffect::Page(e) => &e.id,
        }
    }
    pub fn on(&self) -> bool {
        match self {
            ClipEffect::Preset(e) => e.on,
            ClipEffect::Page(e) => e.on,
        }
    }
    /// TS `isPageEffect`.
    pub fn is_page(&self) -> bool {
        matches!(self, ClipEffect::Page(_))
    }
    pub fn as_preset(&self) -> Option<&PresetEffect> {
        match self {
            ClipEffect::Preset(e) => Some(e),
            ClipEffect::Page(_) => None,
        }
    }
    pub fn as_page(&self) -> Option<&PageEffect> {
        match self {
            ClipEffect::Page(e) => Some(e),
            ClipEffect::Preset(_) => None,
        }
    }
}

impl Schema for ClipEffect {
    fn check(&self, is: &mut Issues, path: &str) {
        match self {
            ClipEffect::Preset(e) => e.check(is, path),
            ClipEffect::Page(e) => e.check(is, path),
        }
    }
}

// --- Items ---------------------------------------------------------------------------------------------

/// A clip's chroma key: the colour taken out, how far from it still counts, how soft the edge is and how much of the
/// colour's cast is taken off what stays (the last three 0..=1). TS `ChromaSchema`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Chroma {
    pub color: String,
    #[serde(serialize_with = "num::ser")]
    pub range: f64,
    #[serde(serialize_with = "num::ser")]
    pub edge: f64,
    #[serde(serialize_with = "num::ser")]
    pub spill: f64,
}

impl Schema for Chroma {
    fn check(&self, is: &mut Issues, path: &str) {
        is.check(
            is_hex_color(&self.color),
            &join(path, "color"),
            "a colour is #rrggbb",
        );
        for (k, v) in [
            ("range", self.range),
            ("edge", self.edge),
            ("spill", self.spill),
        ] {
            Keyed::Num(v).check(is, &join(path, k), Some(0.0), Some(1.0));
        }
    }
}

/// A steadied clip: how much of the camera's shake is taken out (0..=1), and how much larger the picture is shown so
/// that its moved edges stay out of the frame (worked out when the amount is set). TS `SteadySchema`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Steady {
    #[serde(serialize_with = "num::ser")]
    pub amount: f64,
    #[serde(serialize_with = "num::ser")]
    pub zoom: f64,
}

impl Schema for Steady {
    fn check(&self, is: &mut Issues, path: &str) {
        Keyed::Num(self.amount).check(is, &join(path, "amount"), Some(0.0), Some(1.0));
        Keyed::Num(self.zoom).check(is, &join(path, "zoom"), Some(1.0), Some(2.0));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Vec2 {
    #[serde(serialize_with = "num::ser")]
    pub x: f64,
    #[serde(serialize_with = "num::ser")]
    pub y: f64,
}

/// A pen shape's point in shares of the shape's box from its middle, with its curve handles as offsets from it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ShapePoint {
    #[serde(serialize_with = "num::ser")]
    pub x: f64,
    #[serde(serialize_with = "num::ser")]
    pub y: f64,
    #[serde(
        rename = "in",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub r#in: Option<Vec2>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub out: Option<Vec2>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShapeKind {
    Rect,
    Ellipse,
    Pen,
}

/// The most drawn masks one item has.
pub const SHAPES_MAX: usize = 8;

/// A drawn mask: what lies in it is kept (`invert`: taken away). In project pixels from the middle of the frame, as the
/// item lies before its own transform, which carries its shapes with it; each number can have keys. TS `ShapeSchema`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    pub id: String,
    pub kind: ShapeKind,
    pub x: Keyed,
    pub y: Keyed,
    pub w: Keyed,
    pub h: Keyed,
    /// Degrees, clockwise.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub rotation: Option<Keyed>,
    /// How soft the edge is, in project pixels.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub feather: Option<Keyed>,
    #[serde(
        default,
        skip_serializing_if = "is_false",
        deserialize_with = "only_true"
    )]
    pub invert: bool,
    /// A pen shape's outline, closed; no other kind has one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub points: Option<Vec<ShapePoint>>,
}

impl Shape {
    /// True when any of its numbers has keys.
    pub fn is_keyed(&self) -> bool {
        [&self.x, &self.y, &self.w, &self.h]
            .into_iter()
            .chain(&self.rotation)
            .chain(&self.feather)
            .any(Keyed::is_keyed)
    }
}

impl Schema for Shape {
    fn check(&self, is: &mut Issues, path: &str) {
        is.id(&self.id, &join(path, "id"));
        self.x.check(is, &join(path, "x"), None, None);
        self.y.check(is, &join(path, "y"), None, None);
        self.w.check(is, &join(path, "w"), Some(0.0), None);
        self.h.check(is, &join(path, "h"), Some(0.0), None);
        if let Some(k) = &self.rotation {
            k.check(is, &join(path, "rotation"), None, None);
        }
        if let Some(k) = &self.feather {
            k.check(is, &join(path, "feather"), Some(0.0), Some(1000.0));
        }
        let p = join(path, "points");
        is.check(
            (self.kind == ShapeKind::Pen) == self.points.is_some(),
            &p,
            "a pen shape has points, no other has",
        );
        if let Some(points) = &self.points {
            is.check(
                points.len() >= 3,
                &p,
                "Array must contain at least 3 element(s)",
            );
            is.check(
                points.len() <= 200,
                &p,
                "Array must contain at most 200 element(s)",
            );
        }
    }
}

/// The drawn masks of an item, at least one, their ids unique.
fn check_shapes(is: &mut Issues, shapes: &Option<Vec<Shape>>, path: &str) {
    let Some(ss) = shapes else { return };
    let p = join(path, "shapes");
    is.check(
        !ss.is_empty(),
        &p,
        "Array must contain at least 1 element(s)",
    );
    is.check(
        ss.len() <= SHAPES_MAX,
        &p,
        &format!("Array must contain at most {SHAPES_MAX} element(s)"),
    );
    for (i, s) in ss.iter().enumerate() {
        s.check(is, &join(&p, &i.to_string()));
    }
    let mut ids: Vec<&str> = ss.iter().map(|s| s.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    is.check(ids.len() == ss.len(), &p, "shape ids must be unique");
}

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
    pub volume_db: Keyed,
    pub transform: Transform,
    /// The clip's colour grade.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub color: Option<Color>,
    /// Transform presets (shake, zoom punch, push in, flash) and effect pages, in order.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub effects: Option<Vec<ClipEffect>>,
    /// A mask asset applied to the picture (VFX spec).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub mask: Option<Mask>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub chroma: Option<Chroma>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub steady: Option<Steady>,
    /// Drawn masks (at least one).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub shapes: Option<Vec<Shape>>,
    /// `Some(false)`: the clip's sound is left out (absent = on).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub audio: Option<bool>,
    /// The clip's own sound settings ([`crate::sound`]).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub sound: Option<crate::sound::ClipSound>,
    /// `Some(true)`: the beats of its music are marked on it (absent: they are not).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub beats: Option<bool>,
    /// The item this one was made as a copy of (Subject on top), shown as a pair.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub linked_to: Option<String>,
    /// The same id on clips that belong together (a picture and its detached sound).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub link: Option<String>,
    /// Clip speed (stage 2, [`crate::timemap`]): a number or keys in speed frames; negative plays backwards.
    /// `speed`, `speed_from` and `duration` come together; `in`/`out` are then the source range the clip shows.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub speed: Option<Keyed>,
    /// The source frame where the map starts (speed frame 0); reversed: the exclusive end of the range.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub speed_from: Option<i64>,
    /// Speed frames before the clip's first frame (absent = 0; negative once a start is trimmed back out).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub speed_cut: Option<i64>,
    /// The clip's length on the timeline, set with `speed`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub duration: Option<i64>,
    /// `Some(true)`: where it plays slowly it shows the frames in between, not each one again (only with `speed`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub smooth: Option<bool>,
    /// The transition on the cut at its end ([`crate::cuts`]).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub transition: Option<Transition>,
    /// Fades of its picture and sound, in frames.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub fade_in: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub fade_out: Option<i64>,
    /// Fades of its sound alone, in frames: a frame at a join made by a cut at words, so that it makes no click.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub sound_fade_in: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub sound_fade_out: Option<i64>,
}

impl ClipItem {
    /// The clip's length on the timeline: its `duration` when it has speed, else its source range. TS `clipLength`.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> i64 {
        self.duration.unwrap_or(self.out - self.r#in)
    }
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
    /// Drawn masks (at least one).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub shapes: Option<Vec<Shape>>,
    /// The transition on the cut at its end ([`crate::cuts`]).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub transition: Option<Transition>,
    /// Fades of its picture and sound, in frames.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub fade_in: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub fade_out: Option<i64>,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

/// zod `.optional()` (not `.nullable()`): absent -> None via `default`, but an explicit `null` is rejected.
pub(crate) fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// A flag written only when true: a stored `false` is refused, as the TS `z.literal(true).optional()` does.
fn only_true<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    if bool::deserialize(d)? {
        Ok(true)
    } else {
        Err(serde::de::Error::custom("expected true (or no field)"))
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// The same for a flag written only when false.
fn only_false<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    if bool::deserialize(d)? {
        Err(serde::de::Error::custom("expected false (or no field)"))
    } else {
        Ok(false)
    }
}

fn is_true(b: &bool) -> bool {
    *b
}

fn yes() -> bool {
    true
}

/// `#rrggbb`.
pub(crate) fn is_hex_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|ch| ch.is_ascii_hexdigit())
}

/// `z.number().int().optional()`.
pub(crate) fn present_int<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    num::de_int(d).map(Some)
}

fn default_style() -> String {
    "default".to_string()
}

/// More words than this are no caption.
const WORDS_MAX: usize = 5000;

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
    /// Its own look, over its track's.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub look: Option<CaptionLook>,
    /// Its words with their times ([`crate::caption_words`]).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub words: Option<Vec<CaptionWord>>,
    /// The file (asset id) a speech model heard this line in; gone once somebody changes the line (`ops/engine.rs`).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub heard: Option<String>,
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

/// An adjustment clip: its colour and its built-in effects change the picture beneath it, all of it, for its time range
/// (video tracks only). It has no picture of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdjustmentItem {
    pub id: String,
    #[serde(deserialize_with = "num::de_int")]
    pub start: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub version: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub duration: i64,
    /// The key time of its first frame (absent = 0): its keys keep their place when its start is trimmed or it is split.
    #[serde(
        rename = "in",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub r#in: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub color: Option<Color>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub effects: Option<Vec<PresetEffect>>,
    /// Drawn masks (at least one): where its colour applies.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub shapes: Option<Vec<Shape>>,
}

impl AdjustmentItem {
    /// Moves its first frame to key time `at` (0 is written as absent).
    pub fn set_in(&mut self, at: i64) {
        self.r#in = (at != 0).then_some(at);
    }
}

/// A timeline item, tagged by `type`.
// A clip is the largest item (its speed fields put it past clippy's line); boxing it would change every place that
// builds or matches one, for a few hundred bytes per item.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Item {
    Clip(ClipItem),
    Scene(SceneItem),
    Caption(CaptionItem),
    Sequence(SequenceItem),
    Blur(BlurItem),
    Adjustment(AdjustmentItem),
}

impl Item {
    pub fn id(&self) -> &str {
        match self {
            Item::Clip(i) => &i.id,
            Item::Scene(i) => &i.id,
            Item::Caption(i) => &i.id,
            Item::Sequence(i) => &i.id,
            Item::Blur(i) => &i.id,
            Item::Adjustment(i) => &i.id,
        }
    }
    pub fn set_id(&mut self, id: String) {
        match self {
            Item::Clip(i) => i.id = id,
            Item::Scene(i) => i.id = id,
            Item::Caption(i) => i.id = id,
            Item::Sequence(i) => i.id = id,
            Item::Blur(i) => i.id = id,
            Item::Adjustment(i) => i.id = id,
        }
    }
    pub fn start(&self) -> i64 {
        match self {
            Item::Clip(i) => i.start,
            Item::Scene(i) => i.start,
            Item::Caption(i) => i.start,
            Item::Sequence(i) => i.start,
            Item::Blur(i) => i.start,
            Item::Adjustment(i) => i.start,
        }
    }
    pub fn set_start(&mut self, start: i64) {
        match self {
            Item::Clip(i) => i.start = start,
            Item::Scene(i) => i.start = start,
            Item::Caption(i) => i.start = start,
            Item::Sequence(i) => i.start = start,
            Item::Blur(i) => i.start = start,
            Item::Adjustment(i) => i.start = start,
        }
    }
    pub fn version(&self) -> i64 {
        match self {
            Item::Clip(i) => i.version,
            Item::Scene(i) => i.version,
            Item::Caption(i) => i.version,
            Item::Sequence(i) => i.version,
            Item::Blur(i) => i.version,
            Item::Adjustment(i) => i.version,
        }
    }
    pub fn set_version(&mut self, version: i64) {
        match self {
            Item::Clip(i) => i.version = version,
            Item::Scene(i) => i.version = version,
            Item::Caption(i) => i.version = version,
            Item::Sequence(i) => i.version = version,
            Item::Blur(i) => i.version = version,
            Item::Adjustment(i) => i.version = version,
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
            Item::Adjustment(_) => "adjustment",
        }
    }
    /// TS `itemEnd`: first frame after the item.
    pub fn end(&self) -> i64 {
        match self {
            Item::Clip(i) => i.start + i.len(),
            Item::Sequence(i) => i.start + (i.out - i.r#in),
            Item::Scene(i) => i.start + i.duration,
            Item::Caption(i) => i.start + i.duration,
            Item::Blur(i) => i.start + i.duration,
            Item::Adjustment(i) => i.start + i.duration,
        }
    }
}

impl Schema for Item {
    fn check(&self, is: &mut Issues, path: &str) {
        is.id(self.id(), &join(path, "id"));
        is.min(self.start(), 0, &join(path, "start"));
        is.min(self.version(), 1, &join(path, "version"));
        crate::cuts::check_edges(self, is, path);
        match self {
            Item::Clip(c) => {
                c.volume_db.check(is, &join(path, "volumeDb"), None, None);
                c.transform.check(is, &join(path, "transform"));
                if let Some(col) = &c.color {
                    col.check(is, &join(path, "color"));
                }
                if let Some(es) = &c.effects {
                    let p = join(path, "effects");
                    for (i, e) in es.iter().enumerate() {
                        e.check(is, &join(&p, &i.to_string()));
                    }
                    let mut ids: Vec<&str> = es.iter().map(ClipEffect::id).collect();
                    ids.sort_unstable();
                    ids.dedup();
                    is.check(ids.len() == es.len(), &p, "effect ids must be unique");
                }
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
                for (name, v, (min, max)) in c.sound.iter().flat_map(|s| s.fields()) {
                    is.check(
                        v.is_none_or(|v| (min..=max).contains(&v)),
                        &join(path, &format!("sound.{name}")),
                        &format!("Number must be from {min} to {max}"),
                    );
                }
                is.check(
                    c.sound.is_none_or(|s| s.tone.one_voice != Some(false)),
                    &join(path, "sound.oneVoice"),
                    "Invalid literal value, expected true",
                );
                is.check(
                    c.beats != Some(false),
                    &join(path, "beats"),
                    "Invalid literal value, expected true",
                );
                if let Some(k) = &c.chroma {
                    k.check(is, &join(path, "chroma"));
                }
                if let Some(s) = &c.steady {
                    s.check(is, &join(path, "steady"));
                }
                check_shapes(is, &c.shapes, path);
                is.check(
                    c.link.as_deref() != Some(""),
                    &join(path, "link"),
                    "String must contain at least 1 character(s)",
                );
                let sp = join(path, "speed");
                if let Some(s) = &c.speed {
                    s.check(is, &sp, None, None);
                }
                use crate::timemap::FRAME_LIMIT;
                let at_most = format!("Number must be less than or equal to {FRAME_LIMIT}");
                if let Some(f) = c.speed_from {
                    is.min(f, 0, &join(path, "speedFrom"));
                    is.check(f <= FRAME_LIMIT, &join(path, "speedFrom"), &at_most);
                }
                if let Some(cut) = c.speed_cut {
                    is.min(cut, -FRAME_LIMIT, &join(path, "speedCut"));
                    is.check(cut <= FRAME_LIMIT, &join(path, "speedCut"), &at_most);
                }
                if let Some(d) = c.duration {
                    use crate::timemap::DURATION_MAX;
                    is.min(d, 1, &join(path, "duration"));
                    is.check(
                        d <= DURATION_MAX,
                        &join(path, "duration"),
                        &format!("Number must be less than or equal to {DURATION_MAX}"),
                    );
                }
                is.check(
                    c.out > c.r#in,
                    &join(path, "out"),
                    "clip out must be greater than in",
                );
                // As the TS refinement after `out > in`: speed's size, sign and span, and the fields that come
                // together.
                if let Some(s) = &c.speed {
                    for (sub, message) in crate::timemap::speed_issues(s) {
                        let p = if sub.is_empty() {
                            sp.clone()
                        } else {
                            join(&sp, &sub)
                        };
                        is.check(false, &p, &message);
                    }
                }
                if c.speed.is_some() || c.speed_from.is_some() || c.duration.is_some() {
                    let fields = [
                        ("speed", c.speed.is_some()),
                        ("speedFrom", c.speed_from.is_some()),
                        ("duration", c.duration.is_some()),
                    ];
                    for (name, set) in fields {
                        is.check(
                            set,
                            &join(path, name),
                            "speed, speedFrom and duration are set together",
                        );
                    }
                }
                is.check(
                    c.speed_cut.is_none() || c.speed.is_some(),
                    &join(path, "speedCut"),
                    "speedCut needs speed",
                );
                is.check(
                    c.smooth != Some(false),
                    &join(path, "smooth"),
                    "Invalid literal value, expected true",
                );
                is.check(
                    c.smooth.is_none() || c.speed.is_some(),
                    &join(path, "smooth"),
                    "smooth needs speed",
                );
            }
            Item::Scene(s) => {
                is.min(s.r#in, 0, &join(path, "in"));
                is.min(s.duration, 1, &join(path, "duration"));
                s.transform.check(is, &join(path, "transform"));
                check_shapes(is, &s.shapes, path);
            }
            Item::Caption(c) => {
                is.min(c.duration, 1, &join(path, "duration"));
                if let Some(l) = &c.look {
                    l.check(is, &join(path, "look"));
                }
                if let Some(w) = &c.words {
                    let p = join(path, "words");
                    is.check(
                        !w.is_empty(),
                        &p,
                        "Array must contain at least 1 element(s)",
                    );
                    is.check(
                        w.len() <= WORDS_MAX,
                        &p,
                        &format!("Array must contain at most {WORDS_MAX} element(s)"),
                    );
                    if let Some(why) = words_issue(w, &c.text) {
                        is.check(false, &p, why);
                    }
                }
            }
            Item::Sequence(s) => is.check(
                s.out > s.r#in,
                &join(path, "out"),
                "sequence out must be greater than in",
            ),
            Item::Adjustment(a) => {
                is.min(a.duration, 1, &join(path, "duration"));
                if let Some(col) = &a.color {
                    col.check(is, &join(path, "color"));
                }
                if let Some(es) = &a.effects {
                    let p = join(path, "effects");
                    for (i, e) in es.iter().enumerate() {
                        e.check(is, &join(&p, &i.to_string()));
                    }
                    let mut ids: Vec<&str> = es.iter().map(|e| e.id.as_str()).collect();
                    ids.sort_unstable();
                    ids.dedup();
                    is.check(ids.len() == es.len(), &p, "effect ids must be unique");
                }
                check_shapes(is, &a.shapes, path);
            }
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
    /// Its items cannot be edited until it is unlocked. Written only when true.
    #[serde(
        default,
        skip_serializing_if = "is_false",
        deserialize_with = "only_true"
    )]
    pub locked: bool,
    /// With a solo track in a sequence, only the sound of its solo tracks is heard ([`Sequence::heard`]). Written only
    /// when true.
    #[serde(
        default,
        skip_serializing_if = "is_false",
        deserialize_with = "only_true"
    )]
    pub solo: bool,
    /// Off ("Follow cuts" in the studio): a ripple made on another track neither moves this one nor is held up by it
    /// ([`crate::plan`]). Written only when false.
    #[serde(
        default = "yes",
        skip_serializing_if = "is_true",
        deserialize_with = "only_false"
    )]
    pub ripple: bool,
    /// Its row's height in the timeline, in pixels.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_int"
    )]
    pub height: Option<i64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub color: Option<String>,
    /// The name of the group it is folded in.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub group: Option<String>,
    /// Its strip in the mixer ([`crate::sound`]): decibels, and -1 (left) to 1 (right). Absent at 0.
    #[serde(
        default,
        rename = "volumeDb",
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present",
        serialize_with = "num::ser_opt"
    )]
    pub volume_db: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present",
        serialize_with = "num::ser_opt"
    )]
    pub pan: Option<f64>,
    /// It steps back while other tracks speak ([`crate::sound::Duck`]). Absent: it does not.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub duck: Option<crate::sound::Duck>,
    /// A caption track's look, for all its lines.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub look: Option<CaptionLook>,
    /// Sorted by `start`, never overlapping (kept so by the ops).
    pub items: Vec<Item>,
}

/// A track's height in the timeline, least and most.
pub const TRACK_HEIGHT: (i64, i64) = (24, 200);

impl Track {
    /// This track with `items` instead of its own (every other field kept).
    pub fn with_items(&self, items: Vec<Item>) -> Track {
        Track {
            id: self.id.clone(),
            kind: self.kind,
            name: self.name.clone(),
            muted: self.muted,
            locked: self.locked,
            solo: self.solo,
            ripple: self.ripple,
            height: self.height,
            color: self.color.clone(),
            group: self.group.clone(),
            volume_db: self.volume_db,
            pan: self.pan,
            duck: self.duck.clone(),
            look: self.look.clone(),
            items,
        }
    }
}

impl Schema for Track {
    fn check(&self, is: &mut Issues, path: &str) {
        is.id(&self.id, &join(path, "id"));
        if let Some(h) = self.height {
            let (min, max) = TRACK_HEIGHT;
            is.min(h, min, &join(path, "height"));
            is.check(
                h <= max,
                &join(path, "height"),
                &format!("Number must be less than or equal to {max}"),
            );
        }
        if let Some(c) = &self.color {
            is.check(is_hex_color(c), &join(path, "color"), "a colour is #rrggbb");
        }
        if let Some(g) = &self.group {
            // JS string length, as zod counts it.
            is.check(
                (1..=60).contains(&g.encode_utf16().count()),
                &join(path, "group"),
                "a group name is 1 to 60 characters",
            );
        }
        check_fader(is, self.volume_db, &join(path, "volumeDb"));
        if let Some(p) = self.pan {
            is.check(
                (-1.0..=1.0).contains(&p),
                &join(path, "pan"),
                "a pan is -1 (left) to 1 (right)",
            );
        }
        if let Some(d) = &self.duck {
            let path = join(path, "duck");
            for (name, v, (min, max)) in [
                ("by", d.by, crate::sound::DUCK_BY),
                ("fade", d.fade, crate::sound::DUCK_FADE),
            ] {
                is.check(
                    (min..=max).contains(&v),
                    &join(&path, name),
                    &format!("Number must be from {min} to {max}"),
                );
            }
            if let Some(ids) = &d.under {
                is.check(!ids.is_empty(), &join(&path, "under"), "give a track");
                for (i, id) in ids.iter().enumerate() {
                    is.id(id, &join(&path, &format!("under.{i}")));
                }
            }
        }
        if let Some(l) = &self.look {
            l.check(is, &join(path, "look"));
        }
        for (i, it) in self.items.iter().enumerate() {
            it.check(is, &join(path, &format!("items.{i}")));
        }
    }
}

/// A fader's decibels, within [`crate::sound::FADER_DB`].
fn check_fader(is: &mut Issues, db: Option<f64>, path: &str) {
    let (min, max) = crate::sound::FADER_DB;
    if let Some(v) = db {
        is.check(
            (min..=max).contains(&v),
            path,
            &format!("Number must be from {min} to {max}"),
        );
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
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub color: Option<String>,
}

impl Schema for Marker {
    fn check(&self, is: &mut Issues, path: &str) {
        is.id(&self.id, &join(path, "id"));
        is.min(self.at, 0, &join(path, "at"));
        if let Some(c) = &self.color {
            is.check(is_hex_color(c), &join(path, "color"), "a colour is #rrggbb");
        }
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
    /// The master fader of its mixer, in decibels. Absent at 0.
    #[serde(
        default,
        rename = "masterDb",
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present",
        serialize_with = "num::ser_opt"
    )]
    pub master_db: Option<f64>,
    /// Its own size, where it is not the project's (a vertical version beside the film). Absent: the project's.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub size: Option<FrameSize>,
}

/// The size of a picture in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameSize {
    #[serde(deserialize_with = "num::de_int")]
    pub width: i64,
    #[serde(deserialize_with = "num::de_int")]
    pub height: i64,
}

impl Sequence {
    /// Whether `track`'s sound is heard in this sequence: not muted, and solo when any of its tracks is. A sequence
    /// item's track also silences what is nested in it. TS `trackHeard`.
    pub fn heard(&self, track: &Track) -> bool {
        !track.muted && (track.solo || !self.tracks.iter().any(|t| t.solo))
    }

    /// Whether it uses the mixer: a level or a pan of a track, the master.
    fn uses_sound(&self) -> bool {
        self.master_db.is_some()
            || self.tracks.iter().any(|t| {
                t.volume_db.is_some()
                    || t.pan.is_some()
                    || t.duck.is_some()
                    || t.items.iter().any(
                        |i| matches!(i, Item::Clip(c) if c.sound.is_some() || c.beats.is_some()),
                    )
            })
    }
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
        check_fader(is, self.master_db, &join(path, "masterDb"));
        if let Some(s) = self.size {
            is.min(s.width, 1, &join(path, "size.width"));
            is.min(s.height, 1, &join(path, "size.height"));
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
    /// The part of the file that is meant when it is put on a timeline; none: all of it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub marks: Option<Marks>,
}

/// From where to where of a file, in seconds: `out` is where the first frame after the part begins.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Marks {
    #[serde(serialize_with = "num::ser")]
    pub r#in: f64,
    #[serde(serialize_with = "num::ser")]
    pub out: f64,
}

impl Marks {
    /// The part in frames, of a file with `length` of them; none when nothing of it is in the file. TS `markedPart`.
    pub fn frames(self, fps: f64, length: i64) -> Option<(i64, i64)> {
        let frame = |s: f64| (s * fps).round() as i64;
        let (from, to) = (frame(self.r#in), frame(self.out).min(length));
        (to > from).then_some((from, to))
    }
}

impl Schema for Asset {
    fn check(&self, is: &mut Issues, path: &str) {
        is.id(&self.id, &join(path, "id"));
        is.min(self.duration_frames, 0, &join(path, "durationFrames"));
        if let Some(m) = self.marks {
            let at = join(path, "marks");
            is.check(m.r#in >= 0.0, &join(&at, "in"), "must not be below 0");
            is.check(m.out > m.r#in, &join(&at, "out"), "out must be after in");
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(serialize_with = "num::ser")]
    pub loudness_lufs: f64,
    /// `Some(true)`: the export is as loud as the mix is, and `loudness_lufs` does not count.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub as_mixed: Option<bool>,
}

impl Settings {
    /// The loudness the export gets (LUFS); None: the mix's own.
    pub fn export_loudness(&self) -> Option<f64> {
        (self.as_mixed != Some(true)).then_some(self.loudness_lufs)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    /// 1, 2 or 3: written as [`schema_version`] gives it.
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
    /// The media library's folders. Written only when there are any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bins: Vec<crate::bins::Bin>,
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

impl Project {
    pub fn size(&self) -> FrameSize {
        FrameSize {
            width: self.width,
            height: self.height,
        }
    }

    /// The size of the picture of a sequence: its own, else the project's. TS `frameOf`.
    pub fn frame_of(&self, s: &Sequence) -> FrameSize {
        s.size.unwrap_or_else(|| self.size())
    }
}

impl Schema for Project {
    fn check(&self, is: &mut Issues, path: &str) {
        is.check(
            SCHEMA_VERSIONS.contains(&self.schema),
            &join(path, "schema"),
            "Invalid input: this OVS reads project schema 1, 2 or 3",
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
        for (i, b) in self.bins.iter().enumerate() {
            b.check(is, &join(path, &format!("bins.{i}")));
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
/// The project file versions this OVS reads: 1 when the project uses nothing of stage 1 (keyed numbers, colour,
/// effects, width/height scale, crop, anchor, flip, blend) or clip speed, so it stays byte-identical and opens in OVS
/// 0.1.5 and older; 2 when it does; 3 when it uses anything of the pro editor, from which on OVS reads 3. An older OVS
/// refuses what it cannot read instead of dropping those fields on its next save.
pub const SCHEMA_VERSIONS: [i64; 3] = [1, 2, 3];

/// Whether an item uses something only version 3 holds: every new field or kind of the pro editor belongs here. The TS
/// `proItem`.
fn pro_item(it: &Item) -> bool {
    matches!(it, Item::Adjustment(_))
        || it.transition().is_some()
        || it.fades() != (None, None)
        || matches!(it, Item::Clip(c) if c.color.as_ref().is_some_and(|c| c.has_grade() || c.has_pick()))
        || matches!(it, Item::Clip(c) if c.chroma.is_some() || c.steady.is_some() || c.shapes.is_some() || c.smooth.is_some())
        || it.sound_fades() != (None, None)
        || matches!(it, Item::Scene(s) if s.shapes.is_some())
        || matches!(it, Item::Caption(c) if c.look.is_some() || c.words.is_some() || c.heard.is_some())
        // A curve with handles, wherever the item keeps its keys.
        || serde_json::to_string(it).is_ok_and(|s| s.contains(r#""ease":"bezier""#))
}

/// The same for a whole sequence. The TS `proSequence`.
fn pro_sequence(s: &Sequence) -> bool {
    s.size.is_some()
        || s.uses_sound()
        || s.tracks
            .iter()
            .any(|t| t.look.is_some() || t.items.iter().any(pro_item))
}

/// The version a project with these sequences is written with (see [`SCHEMA_VERSIONS`]). The TS `schemaVersion`.
pub fn schema_version<'a>(sequences: impl IntoIterator<Item = &'a Sequence>) -> i64 {
    fn uses(t: &Transform) -> bool {
        [&t.x, &t.y, &t.scale, &t.rotation, &t.opacity]
            .iter()
            .any(|v| v.is_keyed())
            || [
                &t.scale_x,
                &t.scale_y,
                &t.crop_left,
                &t.crop_right,
                &t.crop_top,
                &t.crop_bottom,
                &t.anchor_x,
                &t.anchor_y,
            ]
            .iter()
            .any(|v| v.is_some())
            || t.flip_x.is_some()
            || t.flip_y.is_some()
            || t.blend.is_some()
    }
    let sequences: Vec<&Sequence> = sequences.into_iter().collect();
    if sequences.iter().any(|s| pro_sequence(s)) {
        return 3;
    }
    let used = sequences
        .into_iter()
        .flat_map(|s| &s.tracks)
        .flat_map(|t| &t.items)
        .any(|it| match it {
            Item::Clip(c) => {
                uses(&c.transform)
                    || c.volume_db.is_keyed()
                    || c.color.is_some()
                    || c.effects.is_some()
                    || c.speed.is_some()
                    || c.speed_from.is_some()
                    || c.speed_cut.is_some()
                    || c.duration.is_some()
            }
            Item::Scene(s) => uses(&s.transform),
            _ => false,
        });
    if used { 2 } else { 1 }
}

pub fn create_project(name: &str, opts: CreateProjectOpts) -> (Project, Sequence) {
    let sequence = crate::timeline_copy::empty_sequence("Main");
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
            as_mixed: None,
        },
        look_pins: IndexMap::new(),
        technique_pins: IndexMap::new(),
        style_pin: None,
        bins: vec![],
    };
    (project, sequence)
}
