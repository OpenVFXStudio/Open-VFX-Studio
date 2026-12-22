//! The sound tools: the master level, and the sound settings of clips.
use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use crate::session::{ToolSession, arg, fail};
use crate::{ClientError, Core};

/// The settings `set_sound` takes: those of `Clip.sound`.
const SETTINGS: [&str; 7] = ["pan", "low", "mid", "high", "even", "clarity", "denoise"];

impl ToolSession {
    /// `set_master`: the level of everything a sequence plays.
    pub(crate) async fn set_master<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let seq = self.sequence_arg(c, a).await?;
        let op = json!({"op": "setMaster", "sequence": seq, "volumeDb": arg(a, "volumeDb")});
        self.apply(c, a, vec![op]).await
    }

    /// `set_ducking`: a track gets quieter while others speak. What is not given stays as it is, or as it starts.
    pub(crate) async fn set_ducking<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let seq = self.sequence_arg(c, a).await?;
        let track = match self.track_of(c, &seq, arg(a, "track")).await? {
            Ok(t) => t.id,
            Err(e) => return Ok(e),
        };
        let duck = if a.get("off") == Some(&json!(true)) {
            if ["by", "fade", "under"].iter().any(|k| a.contains_key(*k)) {
                return Ok(fail("Invalid: off takes no by, fade or under."));
            }
            Value::Null
        } else {
            let sq = self.sequence(c, &seq).await?;
            let mut duck = (sq["tracks"].as_array().into_iter().flatten())
                .find(|t| t["id"] == track.as_str())
                .and_then(|t| t.get("duck"))
                .cloned()
                .unwrap_or_else(|| json!({"by": 12, "fade": 0.5}));
            for k in ["by", "fade"] {
                if let Some(v) = a.get(k) {
                    duck[k] = v.clone();
                }
            }
            if let Some(names) = a.get("under") {
                let mut ids = vec![];
                for n in names.as_array().into_iter().flatten() {
                    match self.track_of(c, &seq, n).await? {
                        Ok(t) if t.id == track => {
                            return Ok(fail("Invalid: a track cannot get quieter for itself."));
                        }
                        Ok(t) => ids.push(t.id),
                        Err(e) => return Ok(e),
                    }
                }
                duck["under"] = json!(ids);
            }
            duck
        };
        let op = json!({"op": "setTrack", "sequence": seq, "track": track, "patch": {"duck": duck}});
        self.apply(c, a, vec![op]).await
    }

    /// `set_sound`: pan, bands and voice tools of some clips, or of every clip of a track, as one edit.
    pub(crate) async fn set_sound<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let sound: Map<String, Value> = SETTINGS
            .iter()
            .filter_map(|k| Some((k.to_string(), a.get(*k)?.clone())))
            .collect();
        if sound.is_empty() {
            return Ok(fail(format!(
                "Invalid: give what to set: {}.",
                SETTINGS.join(", ")
            )));
        }
        let seq = self.sequence_arg(c, a).await?;
        let items: Vec<String> = match (a.get("items"), a.get("track")) {
            (Some(i), None) => i
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
            (None, Some(t)) => {
                let track = match self.track_of(c, &seq, t).await? {
                    Ok(t) => t,
                    Err(e) => return Ok(e),
                };
                let sq = self.sequence(c, &seq).await?;
                (sq["tracks"].as_array().into_iter().flatten())
                    .filter(|t| t["id"] == track.id.as_str())
                    .flat_map(|t| t["items"].as_array().into_iter().flatten())
                    .filter(|i| i["type"] == "clip")
                    .filter_map(|i| i["id"].as_str().map(String::from))
                    .collect()
            }
            _ => {
                return Ok(fail(
                    "Invalid: give items (clip ids) or track, one of them.",
                ));
            }
        };
        if items.is_empty() {
            return Ok(fail("NotFound: there is no clip to set the sound of."));
        }
        let mut ops = vec![];
        for id in items {
            let version = self.expected_version(c, &seq, &id).await?;
            ops.push(json!({"op": "setItem", "sequence": seq, "item": id, "patch": {"sound": sound}, "expect": version}));
        }
        self.apply(c, a, ops).await
    }
}
