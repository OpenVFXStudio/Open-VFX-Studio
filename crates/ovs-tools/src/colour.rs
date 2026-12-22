//! A clip's colour for an agent (pro editor, stage 4): `set_grade`, `copy_grade`, `match_grade`, `add_lut`,
//! `list_luts` and `read_scopes`. Every change is a `setItem` with a `color` patch, as in the studio's Colour tab;
//! keys over time go through `set_keys color.<value>`.
use ovs_project::grade::WHEEL_KEYS;
use ovs_project::pick::PICK_KEYS;
use ovs_project::{ClipItem, Item, Keyed};
use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Map, Value, json};

use crate::session::{ToolSession, arg, arg_num, arg_str, enc, fail, frames, json_result};
use crate::{ClientError, Core};

/// The tools of this module.
pub(crate) const TOOLS: [&str; 6] = [
    "set_grade",
    "copy_grade",
    "match_grade",
    "add_lut",
    "list_luts",
    "read_scopes",
];

const BASIC: [&str; 5] = [
    "exposure",
    "contrast",
    "saturation",
    "temperature",
    "vibrance",
];
const WHEELS: [&str; 3] = ["lift", "gamma", "gain"];
const CURVES: [&str; 4] = ["curve", "curveR", "curveG", "curveB"];

/// Every field of a colour block.
fn fields() -> impl Iterator<Item = &'static str> {
    BASIC
        .into_iter()
        .chain(WHEEL_KEYS)
        .chain(CURVES)
        .chain(["lut", "lutStrength"])
        .chain(PICK_KEYS)
}

/// The `color` patch of `set_grade`'s arguments: a wheel is one number for its three channels or `[red, green, blue]`;
/// 0 and `null` take a value away, and `reset` takes away all that is not given.
fn grade_patch(a: &Map<String, Value>) -> Result<Map<String, Value>, String> {
    let plain = |v: &Value| {
        if v.as_f64() == Some(0.0) {
            Value::Null
        } else {
            v.clone()
        }
    };
    let mut out = Map::new();
    if a.get("reset").and_then(Value::as_bool) == Some(true) {
        out.extend(fields().map(|k| (k.to_string(), Value::Null)));
    }
    for k in BASIC {
        if let Some(v) = a.get(k) {
            out.insert(k.into(), plain(v));
        }
    }
    for w in WHEELS {
        let Some(v) = a.get(w) else { continue };
        let three = match v {
            Value::Array(l) if l.len() == 3 => l.clone(),
            Value::Array(_) => return Err(format!("{w} is a number or [red, green, blue].")),
            one => vec![one.clone(), one.clone(), one.clone()],
        };
        for (ch, v) in ["R", "G", "B"].iter().zip(&three) {
            out.insert(format!("{w}{ch}"), plain(v));
        }
    }
    for k in CURVES {
        if let Some(v) = a.get(k) {
            out.insert(k.to_string(), v.clone());
        }
    }
    for k in ["lut", "lutStrength"] {
        if let Some(v) = a.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    if a.get("lut").is_some_and(Value::is_null) {
        out.insert("lutStrength".into(), Value::Null);
    }
    for k in PICK_KEYS {
        if let Some(v) = a.get(k) {
            let off = v.as_bool() == Some(false);
            out.insert(k.into(), if off { Value::Null } else { v.clone() });
        }
    }
    // Without its colour the rest of a pick means nothing.
    if a.get("pick").is_some_and(Value::is_null) {
        out.extend(PICK_KEYS.map(|k| (k.to_string(), Value::Null)));
    }
    if out.is_empty() {
        return Err("give what to set: exposure, contrast, saturation, temperature, vibrance, lift, gamma, gain, a curve, a lut, a pick or reset.".into());
    }
    Ok(out)
}

/// The colour of `c` at its key time `k` as plain values, and `null` for every field it has none of: a patch that
/// makes another clip's colour the same.
fn copied(c: &ClipItem, k: f64) -> Map<String, Value> {
    let had = serde_json::to_value(&c.color).unwrap_or_default();
    fields()
        .map(|name| {
            let v = match had.get(name) {
                Some(v) if v.get("keys").is_some() => {
                    match serde_json::from_value::<Keyed>(v.clone()) {
                        Ok(keyed) => json!((keyed.at(k) * 1000.0).round() / 1000.0),
                        Err(_) => Value::Null,
                    }
                }
                Some(v) => v.clone(),
                None => Value::Null,
            };
            let zero_counts = name == "lutStrength" || PICK_KEYS.contains(&name);
            let gone = v.as_f64() == Some(0.0) && !zero_counts;
            (name.to_string(), if gone { Value::Null } else { v })
        })
        .collect()
}

/// `get_frame`'s `picked`: the frame with what clip `item`'s one colour picks shown.
pub(crate) async fn picked_frame<C: Core>(
    c: &C,
    seq: &str,
    item: &str,
    at: i64,
) -> Result<CallToolResult, ClientError> {
    let path = format!(
        "/api/colour/picked?sequence={}&item={}&at={at}",
        enc(seq),
        enc(item)
    );
    let r = c.request("GET", &path, None).await?;
    let png = r["png"].as_str().unwrap_or_default().to_string();
    Ok(CallToolResult::success(vec![ContentBlock::image(
        png,
        "image/png",
    )]))
}

impl ToolSession {
    pub(crate) async fn colour_tool<C: Core>(
        &self,
        name: &str,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let (fps, main) = self.fps_info(c).await?;
        let seq = arg_str(a, "sequence").unwrap_or(main);
        let set = |item: &str, color: &Map<String, Value>, version: Value| json!({"op": "setItem", "sequence": seq, "item": item, "patch": {"color": color}, "expect": version});
        match name {
            "set_grade" => {
                let color = match grade_patch(a) {
                    Ok(p) => p,
                    Err(e) => return Ok(fail(format!("Invalid: {e}"))),
                };
                let id = arg_str(a, "item").unwrap_or_default();
                let version = self.expected_version(c, &seq, &id).await?;
                self.apply(c, a, vec![set(&id, &color, version)]).await
            }
            "copy_grade" => {
                let from = arg_str(a, "from").unwrap_or_default();
                let clip = match self.item_for_keys(c, &seq, &from).await? {
                    Ok((Item::Clip(clip), _)) => clip,
                    Ok(_) => {
                        return Ok(fail(format!(
                            "Invalid: {from} is not a clip; only clips have colour."
                        )));
                    }
                    Err(e) => return Ok(e),
                };
                // Its colour where its picture is asked for, else in its middle.
                let cut = match arg_num(a, "atSec") {
                    Some(s) => frames(s, fps) - clip.start,
                    None => clip.len() / 2,
                };
                if !(0..clip.len()).contains(&cut) {
                    return Ok(fail(format!("Invalid: atSec is not inside {from}.")));
                }
                let color = copied(
                    &clip,
                    ovs_project::item_key_frame(&Item::Clip(clip.clone()), cut) as f64,
                );
                let mut ops = vec![];
                for id in a.get("to").and_then(Value::as_array).into_iter().flatten() {
                    let id = id.as_str().unwrap_or_default();
                    if id == from {
                        continue;
                    }
                    let version = self.expected_version(c, &seq, id).await?;
                    ops.push(set(id, &color, version));
                }
                if ops.is_empty() {
                    return Ok(fail("Invalid: to names the other clips to give it to."));
                }
                self.apply(c, a, ops).await
            }
            "match_grade" => {
                let item = arg_str(a, "item").unwrap_or_default();
                let version = self.expected_version(c, &seq, &item).await?;
                let mut body = json!({ "sequence": seq, "item": item, "to": arg(a, "to") });
                for (k, sec) in [("at", "atSec"), ("toAt", "toAtSec")] {
                    if let Some(s) = arg_num(a, sec) {
                        body[k] = json!(frames(s, fps));
                    }
                }
                let r = c.request("POST", "/api/colour/match", Some(&body)).await?;
                let Some(color) = r["color"].as_object() else {
                    return Ok(fail("The clips could not be matched."));
                };
                let mut extra = Map::new();
                extra.insert(
                    "wheels".into(),
                    json!(
                        color
                            .iter()
                            .filter(|(_, v)| !v.is_null())
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect::<Map<_, _>>()
                    ),
                );
                for (k, at) in [("comparedAtSec", "at"), ("withAtSec", "toAt")] {
                    extra.insert(
                        k.into(),
                        json!((r[at].as_f64().unwrap_or(0.0) / fps * 100.0).round() / 100.0),
                    );
                }
                self.apply_with(c, a, vec![set(&item, color, version)], extra)
                    .await
            }
            "add_lut" => {
                let body = json!({ "paths": arg(a, "paths"), "actor": self.actor() });
                let mut r = c.request("POST", "/api/luts", Some(&body)).await?;
                r["next"] =
                    json!("Give one to a clip with set_grade({item, lut: <path>, lutStrength?}).");
                Ok(json_result(&r))
            }
            "list_luts" => Ok(json_result(&c.request("GET", "/api/luts", None).await?)),
            _ => {
                let at = frames(arg_num(a, "atSec").unwrap_or(0.0), fps);
                let path = format!("/api/colour/scopes?sequence={}&at={at}", enc(&seq));
                Ok(json_result(&c.request("GET", &path, None).await?))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(a: Value) -> Result<Value, String> {
        grade_patch(a.as_object().unwrap()).map(Value::Object)
    }

    #[test]
    fn a_wheel_is_one_number_or_three() {
        assert_eq!(
            patch(json!({"item": "c", "lift": [0.1, 0, -0.1], "gain": 0.2})).unwrap(),
            json!({"liftR": 0.1, "liftG": null, "liftB": -0.1, "gainR": 0.2, "gainG": 0.2, "gainB": 0.2})
        );
        assert!(patch(json!({"lift": [0.1, 0]})).is_err());
        assert!(patch(json!({"item": "c"})).is_err());
    }

    #[test]
    fn reset_takes_away_what_is_not_given_and_no_lut_no_strength() {
        let p = patch(json!({"reset": true, "saturation": 0.2})).unwrap();
        assert_eq!(p["saturation"], 0.2);
        assert_eq!(p.as_object().unwrap().len(), 5 + 9 + 4 + 2 + 4);
        assert!(p["curveG"].is_null() && p["gammaB"].is_null());
        assert_eq!(
            patch(json!({"lut": null})).unwrap(),
            json!({"lut": null, "lutStrength": null})
        );
    }

    #[test]
    fn a_pick_goes_whole_and_not_inverted_is_no_field() {
        assert_eq!(
            patch(json!({"pick": "#c81e1e", "pickRange": 0, "pickInvert": false})).unwrap(),
            json!({"pick": "#c81e1e", "pickRange": 0, "pickInvert": null})
        );
        assert_eq!(
            patch(json!({"pick": null, "pickEdge": 0.2})).unwrap(),
            json!({"pick": null, "pickRange": null, "pickEdge": null, "pickInvert": null})
        );
    }
}
