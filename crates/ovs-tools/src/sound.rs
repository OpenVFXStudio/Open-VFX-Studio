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
