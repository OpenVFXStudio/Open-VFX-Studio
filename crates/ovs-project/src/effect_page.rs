//! Effect pages (stage 3): the `ovs-effect:` header on a page's first line, the settings it declares, a clip's
//! settings checked against it, and the props a page gets at a key time.
//!
//! The header is `<!-- ovs-effect: {json} -->` with `{title, about, settings: [...], alpha?, ko?: {title, about,
//! labels}, i18n?: {<language>: the same}}`; `settings` is an array (order kept) of flat `{name, kind, label?, ...}` objects: `number` with `min`,
//! `max`, `default`, `step?`; `color` with a `#rrggbb` default; `toggle` with a flag; `choice` with `options` and one
//! of them as `default`. Plan: Open-VFX-Studio-dev plans/2026-12-18-effect-pages ("Calls made in this plan", Task 3).
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::keys::Keyed;
use crate::schema::{PageEffect, SettingValue, num, setting_name_issue};

/// The header of an effect page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectHeader {
    pub title: String,
    pub about: String,
    #[serde(default)]
    pub settings: Vec<SettingSpec>,
    /// The page makes transparency of its own (the render then keeps an alpha channel).
    #[serde(default)]
    pub alpha: bool,
    /// Korean title, about and setting labels (by setting name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ko: Option<Localized>,
    /// The same for any language, by its tag (`ja`, `zh-Hant`, `pt-BR`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub i18n: Option<IndexMap<String, Localized>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Localized {
    pub title: String,
    pub about: String,
    #[serde(default)]
    pub labels: IndexMap<String, String>,
}

/// One setting of the header, flat on the wire: `{name, label?, kind, ...the kind's fields}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingSpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(flatten)]
    pub kind: SettingKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SettingKind {
    /// Takes keys on a clip; every value within `min..max`.
    Number {
        #[serde(serialize_with = "num::ser")]
        min: f64,
        #[serde(serialize_with = "num::ser")]
        max: f64,
        #[serde(serialize_with = "num::ser")]
        default: f64,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            serialize_with = "num::ser_opt"
        )]
        step: Option<f64>,
    },
    /// `#rrggbb`.
    Color {
        default: String,
    },
    Toggle {
        default: bool,
    },
    /// One of `options`; the shader gets its index.
    Choice {
        options: Vec<String>,
        default: String,
    },
}

/// How the header is written, for refusals.
pub const HEADER_FORM: &str =
    r#"<!-- ovs-effect: {"title": "...", "about": "...", "settings": [...]} -->"#;
/// How the header's part for one language (`ko`, and each of `i18n`) is written, for refusals.
pub const KO_FORM: &str = r#"{"title": "...", "about": "...", "labels": {...}}"#;
pub const I18N_FORM: &str = r#"{"ja": {"title": "...", "about": "...", "labels": {...}}}"#;
/// The most languages `i18n` holds.
pub const MAX_LANGUAGES: usize = 64;

/// The header of an effect page from its first line. `text` may be the whole page: only its first line is read (a
/// byte order mark and surrounding spaces ignored). The message of a refusal names what is wrong.
pub fn parse_effect_header(text: &str) -> Result<EffectHeader, String> {
    let line = text.split('\n').next().unwrap_or_default();
    let line = line.trim_start_matches('\u{feff}').trim();
    let first_line = || format!("the first line of an effect page is its header: {HEADER_FORM}");
    let Some(rest) = line.strip_prefix("<!--") else {
        return Err(first_line());
    };
    let Some(rest) = rest.trim_start().strip_prefix("ovs-effect:") else {
        return Err(first_line());
    };
    let Some(json) = rest.strip_suffix("-->") else {
        return Err(format!(
            "the effect header ends with --> on the page's first line: {HEADER_FORM}"
        ));
    };
    let v: Value = serde_json::from_str(json.trim())
        .map_err(|e| format!("the effect header is not JSON ({e}): {HEADER_FORM}"))?;
    // serde reads a struct from an array of its fields too (`["Glow", "", [], false, null]`): only objects here, as
    // the TS parser (`packages/scene/src/effect-header.ts`) reads them.
    if !v.is_object() {
        return Err(format!("the effect header is a JSON object: {HEADER_FORM}"));
    }
    if v.get("ko").is_some_and(|k| !k.is_null() && !k.is_object()) {
        return Err(format!("the effect header's ko is an object: {KO_FORM}"));
    }
    if v.get("i18n").is_some_and(|i| {
        !i.is_null()
            && !i
                .as_object()
                .is_some_and(|o| o.values().all(Value::is_object))
    }) {
        return Err(format!(
            "the effect header's i18n is an object by language: {I18N_FORM}"
        ));
    }
    let h: EffectHeader =
        serde_json::from_value(v).map_err(|e| format!("the effect header: {e}"))?;
    check_header(&h)?;
    Ok(h)
}

/// A number as JS's `String(v)` writes it, for messages: `1` (not `1.0`), `0.5`, `1e+21`, `1e-7`; the TS header
/// parser writes the same. The shortest digits that read back as `v` (Rust's `{:e}`), placed by ECMAScript's
/// Number::toString rule.
fn js(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    if v == 0.0 {
        return "0".into();
    }
    let e = format!("{:e}", v.abs());
    let (mantissa, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    // The decimal point sits after `n` digits.
    let n = exp.parse::<i32>().unwrap_or(0) + 1;
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let m = if k == 1 {
            digits.clone()
        } else {
            format!("{}.{}", &digits[..1], &digits[1..])
        };
        format!("{m}e{}{}", if n > 0 { '+' } else { '-' }, (n - 1).abs())
    };
    if v < 0.0 { format!("-{body}") } else { body }
}

/// True when JS takes `key` for an array index (`0`, or digits without a leading zero up to 2^32 − 2): an object
/// lists those keys first, in number order, whatever the text's order.
fn is_array_index(key: &str) -> bool {
    (key == "0"
        || (!key.starts_with('0') && !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit())))
        && key.parse::<u64>().is_ok_and(|n| n <= 4_294_967_294)
}

/// `#rrggbb`.
pub fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn quoted(options: &[String]) -> String {
    options
        .iter()
        .map(|o| format!("{o:?}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The most settings a header lists, and the most options a choice has.
pub const MAX_SETTINGS: usize = 64;
pub const MAX_OPTIONS: usize = 64;
/// The longest title (characters), in any language.
pub const MAX_TITLE: usize = 80;
/// The longest about and setting label (characters), in any language.
pub const MAX_TEXT: usize = 400;

/// The words of GLSL ES 3.00 (keywords, reserved words, built-in types and functions) and `main`: a setting becomes a
/// uniform of its name in a shader-form page, so none of these may be one (a uniform `length` would hide `length()`).
#[rustfmt::skip]
const GLSL_WORDS: &[&str] = &[
    // keywords and types
    "const", "uniform", "layout", "centroid", "flat", "smooth", "break", "continue", "do", "for", "while",
    "switch", "case", "default", "if", "else", "in", "out", "inout", "float", "int", "void", "bool", "true",
    "false", "invariant", "discard", "return", "mat2", "mat3", "mat4", "mat2x2", "mat2x3", "mat2x4", "mat3x2",
    "mat3x3", "mat3x4", "mat4x2", "mat4x3", "mat4x4", "vec2", "vec3", "vec4", "ivec2", "ivec3", "ivec4", "bvec2",
    "bvec3", "bvec4", "uint", "uvec2", "uvec3", "uvec4", "lowp", "mediump", "highp", "precision", "sampler2D",
    "sampler3D", "samplerCube", "sampler2DShadow", "samplerCubeShadow", "sampler2DArray", "sampler2DArrayShadow",
    "isampler2D", "isampler3D", "isamplerCube", "isampler2DArray", "usampler2D", "usampler3D", "usamplerCube",
    "usampler2DArray", "struct",
    // reserved for later versions
    "attribute", "varying", "coherent", "volatile", "restrict", "readonly", "writeonly", "resource", "atomic_uint",
    "noperspective", "patch", "sample", "subroutine", "common", "partition", "active", "asm", "class", "union",
    "enum", "typedef", "template", "this", "goto", "inline", "noinline", "public", "static", "extern", "external",
    "interface", "long", "short", "double", "half", "fixed", "unsigned", "superp", "input", "output", "hvec2",
    "hvec3", "hvec4", "dvec2", "dvec3", "dvec4", "fvec2", "fvec3", "fvec4", "sampler3DRect", "filter", "image1D",
    "image2D", "image3D", "imageCube", "iimage1D", "iimage2D", "iimage3D", "iimageCube", "uimage1D", "uimage2D",
    "uimage3D", "uimageCube", "image1DArray", "image2DArray", "iimage1DArray", "iimage2DArray", "uimage1DArray",
    "uimage2DArray", "image1DShadow", "image2DShadow", "image1DArrayShadow", "image2DArrayShadow", "imageBuffer",
    "iimageBuffer", "uimageBuffer", "sampler1D", "sampler1DShadow", "sampler1DArray", "sampler1DArrayShadow",
    "isampler1D", "isampler1DArray", "usampler1D", "usampler1DArray", "sampler2DRect", "sampler2DRectShadow",
    "isampler2DRect", "usampler2DRect", "samplerBuffer", "isamplerBuffer", "usamplerBuffer", "sampler2DMS",
    "isampler2DMS", "usampler2DMS", "sampler2DMSArray", "isampler2DMSArray", "usampler2DMSArray", "sizeof", "cast",
    "namespace", "using",
    // built-in functions
    "radians", "degrees", "sin", "cos", "tan", "asin", "acos", "atan", "sinh", "cosh", "tanh", "asinh", "acosh",
    "atanh", "pow", "exp", "log", "exp2", "log2", "sqrt", "inversesqrt", "abs", "sign", "floor", "trunc", "round",
    "roundEven", "ceil", "fract", "mod", "modf", "min", "max", "clamp", "mix", "step", "smoothstep", "isnan",
    "isinf", "floatBitsToInt", "floatBitsToUint", "intBitsToFloat", "uintBitsToFloat", "packSnorm2x16",
    "unpackSnorm2x16", "packUnorm2x16", "unpackUnorm2x16", "packHalf2x16", "unpackHalf2x16", "length", "distance",
    "dot", "cross", "normalize", "faceforward", "reflect", "refract", "matrixCompMult", "outerProduct", "transpose",
    "determinant", "inverse", "lessThan", "lessThanEqual", "greaterThan", "greaterThanEqual", "equal", "notEqual",
    "any", "all", "not", "textureSize", "texture", "textureProj", "textureLod", "textureOffset", "texelFetch",
    "texelFetchOffset", "textureProjOffset", "textureLodOffset", "textureProjLod", "textureProjLodOffset",
    "textureGrad", "textureGradOffset", "textureProjGrad", "textureProjGradOffset", "dFdx", "dFdy", "fwidth",
    // the shader's entry point
    "main",
];

/// Why GLSL cannot take `name` as a uniform's name, if it cannot.
fn glsl_name_issue(name: &str) -> Option<String> {
    if GLSL_WORDS.contains(&name) {
        Some(format!(
            "{name} is a GLSL word: the shader gets a uniform of each setting's name; choose another name"
        ))
    } else if name.starts_with("gl_") || name.starts_with("GL_") {
        Some(format!(
            "{name}: GLSL keeps names starting gl_ and GL_ for itself; choose another name"
        ))
    } else if name.contains("__") {
        Some(format!(
            "{name}: GLSL keeps names with __ for itself; choose another name"
        ))
    } else {
        None
    }
}

fn check_title(title: &str, what: &str) -> Result<(), String> {
    if title.trim().is_empty() {
        return Err(format!("the effect header's {what} is empty"));
    }
    if title.chars().count() > MAX_TITLE {
        return Err(format!(
            "the effect header's {what} is longer than {MAX_TITLE} characters"
        ));
    }
    Ok(())
}

/// At most [`MAX_TEXT`] characters.
fn check_text(text: &str, what: &str) -> Result<(), String> {
    if text.chars().count() > MAX_TEXT {
        return Err(format!(
            "the effect header's {what} is longer than {MAX_TEXT} characters"
        ));
    }
    Ok(())
}

fn check_header(h: &EffectHeader) -> Result<(), String> {
    check_title(&h.title, "title")?;
    check_text(&h.about, "about")?;
    if h.settings.len() > MAX_SETTINGS {
        return Err(format!(
            "the effect header lists {} settings; at most {MAX_SETTINGS}",
            h.settings.len()
        ));
    }
    let mut names = std::collections::HashSet::new();
    for (i, s) in h.settings.iter().enumerate() {
        let name = &s.name;
        if let Some(m) = setting_name_issue(name) {
            return Err(format!("setting {i} ({name:?}): {m}"));
        }
        if let Some(m) = glsl_name_issue(name) {
            return Err(format!("setting {i} ({name:?}): {m}"));
        }
        if let Some(label) = &s.label {
            check_text(label, &format!("label of setting {name:?}"))?;
        }
        if !names.insert(name.as_str()) {
            return Err(format!(
                "setting {name:?} is listed twice: setting names are unique"
            ));
        }
        match &s.kind {
            SettingKind::Number {
                min,
                max,
                default,
                step,
            } => {
                if ![*min, *max, *default, step.unwrap_or(1.0)]
                    .iter()
                    .all(|v| v.is_finite())
                {
                    return Err(format!("setting {name:?}: its numbers must be finite"));
                }
                if min > max {
                    return Err(format!(
                        "setting {name:?}: min {} is more than max {}",
                        js(*min),
                        js(*max)
                    ));
                }
                if default < min || default > max {
                    return Err(format!(
                        "setting {name:?}: default {} is outside {}..{}",
                        js(*default),
                        js(*min),
                        js(*max)
                    ));
                }
                if step.is_some_and(|s| s <= 0.0) {
                    return Err(format!("setting {name:?}: step must be more than 0"));
                }
            }
            SettingKind::Color { default } => {
                if !is_hex_color(default) {
                    return Err(format!(
                        "setting {name:?}: default {default:?} is not a colour #rrggbb"
                    ));
                }
            }
            SettingKind::Toggle { .. } => {}
            SettingKind::Choice { options, default } => {
                if options.is_empty() {
                    return Err(format!(
                        "setting {name:?}: options must list at least one choice"
                    ));
                }
                if options.len() > MAX_OPTIONS {
                    return Err(format!(
                        "setting {name:?}: {} options; at most {MAX_OPTIONS}",
                        options.len()
                    ));
                }
                let mut seen = std::collections::HashSet::new();
                if let Some(o) = options.iter().find(|o| !seen.insert(o.as_str())) {
                    return Err(format!(
                        "setting {name:?}: option {o:?} is listed twice: options are unique"
                    ));
                }
                if !options.contains(default) {
                    return Err(format!(
                        "setting {name:?}: default {default:?} is not one of its options ({})",
                        quoted(options)
                    ));
                }
            }
        }
    }
    if let Some(ko) = &h.ko {
        check_localized(ko, "Korean", &names)?;
    }
    if let Some(i18n) = &h.i18n {
        if i18n.len() > MAX_LANGUAGES {
            return Err(format!(
                "the effect header's i18n lists {} languages; at most {MAX_LANGUAGES}",
                i18n.len()
            ));
        }
        // Every tag before any words.
        if let Some(tag) =
            first_index(i18n.keys()).or_else(|| i18n.keys().find(|t| !is_language_tag(t)))
        {
            return Err(format!(
                "{tag:?} in the effect header's i18n is no language tag: ja, de, zh-Hant, pt-BR"
            ));
        }
        for (tag, l) in i18n {
            check_localized(l, tag, &names)?;
        }
    }
    Ok(())
}

/// The key JS lists first when it takes some for array indexes: the smallest of them.
fn first_index<'a>(keys: impl Iterator<Item = &'a String>) -> Option<&'a String> {
    keys.filter(|k| is_array_index(k))
        .min_by_key(|k| k.parse::<u64>().unwrap_or(u64::MAX))
}

/// `ja`, `zh-Hant`, `pt-BR`: two or three small letters, then at most three parts of 2-8 letters and digits.
fn is_language_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let base = parts.next().unwrap_or_default();
    let rest: Vec<&str> = parts.collect();
    (2..=3).contains(&base.len())
        && base.bytes().all(|b| b.is_ascii_lowercase())
        && rest.len() <= 3
        && rest
            .iter()
            .all(|p| (2..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// What the header says in one language: `what` is `Korean` for `ko`, else the language's tag.
fn check_localized(
    l: &Localized,
    what: &str,
    names: &std::collections::HashSet<&str>,
) -> Result<(), String> {
    check_title(&l.title, &format!("{what} title"))?;
    check_text(&l.about, &format!("{what} about"))?;
    // A key JS lists first (an array index) names no setting (names start with a letter or _): refused first, the
    // smallest named, so both languages name the same key whatever order the text has.
    if let Some(index) = first_index(l.labels.keys()) {
        return Err(format!(
            "the {what} label {index:?} names no setting of this effect"
        ));
    }
    for (name, label) in &l.labels {
        check_text(label, &format!("{what} label of {name:?}"))?;
    }
    if let Some(label) = l.labels.keys().find(|n| !names.contains(n.as_str())) {
        return Err(format!(
            "the {what} label {label:?} names no setting of this effect"
        ));
    }
    Ok(())
}

/// The settings of a transition page that OVS sets itself on every frame: how far the transition has come, and which of
/// its two pictures the page has.
pub const CUT_PAGE_SETTINGS: [&str; 2] = ["progress", "side"];

/// Whether the page draws a transition: it has a number setting `progress` and a choice `side` with `from` and `to`.
pub fn is_cut_page(h: &EffectHeader) -> bool {
    let has = |name: &str, ok: &dyn Fn(&SettingKind) -> bool| {
        h.settings.iter().any(|s| s.name == name && ok(&s.kind))
    };
    has("progress", &|k| matches!(k, SettingKind::Number { .. }))
        && has(
            "side",
            &|k| matches!(k, SettingKind::Choice { options, .. } if ["from", "to"].iter().all(|o| options.iter().any(|x| x == o))),
        )
}

/// Every setting of the header at its default, in the header's order: what a newly added page effect gets.
pub fn default_settings(h: &EffectHeader) -> IndexMap<String, SettingValue> {
    h.settings
        .iter()
        .map(|s| {
            let v = match &s.kind {
                SettingKind::Number { default, .. } => SettingValue::Num(Keyed::Num(*default)),
                SettingKind::Color { default } | SettingKind::Choice { default, .. } => {
                    SettingValue::Text(default.clone())
                }
                SettingKind::Toggle { default } => SettingValue::Flag(*default),
            };
            (s.name.clone(), v)
        })
        .collect()
}

/// A clip's settings for a page with header `h`: every name one of the header's, of its kind, numbers (each key's
/// value too) within `min..max`, a colour `#rrggbb`, a choice one of the options. A setting left out takes the
/// default. The message names the setting and what it takes.
pub fn check_settings(
    h: &EffectHeader,
    settings: &IndexMap<String, SettingValue>,
) -> Result<(), String> {
    for (name, v) in settings {
        let Some(spec) = h.settings.iter().find(|s| &s.name == name) else {
            let names: Vec<&str> = h.settings.iter().map(|s| s.name.as_str()).collect();
            return Err(if names.is_empty() {
                format!("{name:?} is not a setting of this effect: it has none")
            } else {
                format!(
                    "{name:?} is not a setting of this effect; its settings: {}",
                    names.join(", ")
                )
            });
        };
        match (&spec.kind, v) {
            (SettingKind::Number { min, max, .. }, SettingValue::Num(k)) => {
                let range = format!("{}..{}", js(*min), js(*max));
                let inside = |x: f64| x >= *min && x <= *max;
                match k {
                    Keyed::Num(x) if !inside(*x) => {
                        return Err(format!("{name} is {}, outside {range}", js(*x)));
                    }
                    Keyed::Keys { keys } => {
                        if let Some(key) = keys.iter().find(|key| !inside(key.v)) {
                            return Err(format!(
                                "{name}: the key at frame {} is {}, outside {range}",
                                key.f,
                                js(key.v)
                            ));
                        }
                    }
                    Keyed::Num(_) => {}
                }
            }
            (SettingKind::Number { min, max, .. }, _) => {
                return Err(format!(
                    "{name} is a number in {}..{} (or keys)",
                    js(*min),
                    js(*max)
                ));
            }
            (SettingKind::Color { .. }, SettingValue::Text(s)) if is_hex_color(s) => {}
            (SettingKind::Color { .. }, _) => {
                return Err(format!("{name} is a colour #rrggbb"));
            }
            (SettingKind::Toggle { .. }, SettingValue::Flag(_)) => {}
            (SettingKind::Toggle { .. }, _) => {
                return Err(format!("{name} is true or false"));
            }
            (SettingKind::Choice { options, .. }, SettingValue::Text(s)) if options.contains(s) => {
            }
            (SettingKind::Choice { options, .. }, _) => {
                return Err(format!("{name} is one of {}", quoted(options)));
            }
        }
    }
    Ok(())
}

/// A number as a JSON value the way JS writes it: integral values are integers.
pub(crate) fn js_value(v: f64) -> Value {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 9e15 {
        Value::from(v as i64)
    } else {
        serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number)
    }
}

/// A page effect's settings at key time `key_time` (source frames, where the clip's keys are read): numbers through
/// their keys, text and flags as they are. A setting absent from the clip is absent here (the effect host fills the
/// header's defaults). TS `pagePropsAt` (`packages/project/src/values.ts`); `conformance/keys/values.json` pins both.
pub fn page_props_at(e: &PageEffect, key_time: f64) -> Map<String, Value> {
    e.settings
        .iter()
        .map(|(name, v)| {
            let v = match v {
                SettingValue::Num(k) => js_value(k.at(key_time)),
                SettingValue::Text(s) => Value::String(s.clone()),
                SettingValue::Flag(b) => Value::Bool(*b),
            };
            (name.clone(), v)
        })
        .collect()
}
