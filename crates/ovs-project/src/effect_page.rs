//! Effect pages (stage 3): the `ovs-effect:` header on a page's first line, the settings it declares, a clip's
//! settings checked against it, and the props a page gets at a key time.
//!
//! The header is `<!-- ovs-effect: {json} -->` with `{title, about, settings: [...], alpha?, ko?: {title, about,
//! labels}}`; `settings` is an array (order kept) of flat `{name, kind, label?, ...}` objects: `number` with `min`,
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
    let h: EffectHeader =
        serde_json::from_value(v).map_err(|e| format!("the effect header: {e}"))?;
    check_header(&h)?;
    Ok(h)
}

/// A number as JS writes it (`1`, not `1.0`), for messages.
fn js(v: f64) -> String {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 9e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

fn quoted(options: &[String]) -> String {
    options
        .iter()
        .map(|o| format!("{o:?}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn check_header(h: &EffectHeader) -> Result<(), String> {
    if h.title.trim().is_empty() {
        return Err("the effect header's title is empty".into());
    }
    for (i, s) in h.settings.iter().enumerate() {
        let name = &s.name;
        if let Some(m) = setting_name_issue(name) {
            return Err(format!("setting {i} ({name:?}): {m}"));
        }
        if h.settings[..i].iter().any(|o| &o.name == name) {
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
                if !options.contains(default) {
                    return Err(format!(
                        "setting {name:?}: default {default:?} is not one of its options ({})",
                        quoted(options)
                    ));
                }
            }
        }
    }
    Ok(())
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
fn js_value(v: f64) -> Value {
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
