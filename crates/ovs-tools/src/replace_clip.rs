//! `replace_clip`: another file in a clip's place ([`ovs_project::replace`], the studio's Replace with).
use std::collections::HashMap;

use ovs_project::replace::{ReplaceOpts, Said, Taken, WhenShort, replace_clip};
use ovs_project::{Asset, Item};
use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use super::{ASK_FIRST, View, say, sec};
use crate::session::{ToolSession, arg_num, arg_str, frames, json_result};
use crate::{ClientError, Core};

/// What was taken off, and how to have it again for the new file.
fn taken(t: Taken) -> &'static str {
    match t {
        Taken::Mask => "the found mask (make_mask makes one for the new file)",
        Taken::Cutout => "the Subject-on-top copy (subject_on_top)",
        Taken::Steady => "steadying (set_steady)",
        Taken::Noise => "noise removal (remove_noise)",
    }
}

fn clip<'a>(v: &'a View, id: &str) -> Option<&'a ovs_project::ClipItem> {
    v.items().find_map(|(_, it)| match it {
        Item::Clip(c) if c.id == id => Some(c),
        _ => None,
    })
}

impl ToolSession {
    pub(crate) async fn replace_clip<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let item = arg_str(a, "item").unwrap_or_default();
        let asset = arg_str(a, "asset").unwrap_or_default();
        let short = match arg_str(a, "short").as_deref() {
            Some("cut") => Some(WhenShort::Cut),
            Some("slow") => Some(WhenShort::Slow),
            _ => None,
        };
        let plan = |v: &View| -> Result<(ovs_project::plan::Plan, Said), String> {
            let Some(it) = clip(v, &item) else {
                return Err(format!(
                    "Invalid: {item} is no clip; only a clip plays a file."
                ));
            };
            let known = |id: &str| serde_json::from_value::<Asset>(v.assets[id].clone()).ok();
            let Some(file) = known(&asset) else {
                return Err(format!(
                    "NotFound: no asset {asset} in the project; list_assets lists them, import_media adds a file."
                ));
            };
            if file.missing == Some(true) {
                return Err(format!(
                    "Invalid: the file of {asset} is missing (relink_media)."
                ));
            }
            let files: HashMap<&str, Asset> = known(&it.asset)
                .into_iter()
                .map(|f| (it.asset.as_str(), f))
                .collect();
            let o = ReplaceOpts {
                linked: a.get("linked") != Some(&Value::Bool(false)),
                from: arg_num(a, "fromSec").map(|s| frames(s, v.fps)).or_else(|| {
                    // As the studio: from where the part the user marked begins.
                    let (from, _) = file.marks?.frames(v.fps, file.duration_frames?)?;
                    Some(from)
                }),
                short,
            };
            Ok(replace_clip(&v.seq, &item, &file, o, &|id| files.get(id)))
        };
        let made = self.planned(c, a, std::slice::from_ref(&item), |v| {
            let (plan, said) = plan(v)?;
            if said.unfit {
                return Err(format!(
                    "Invalid: {asset} cannot go there: a clip with a picture takes a video or an image, a sound clip a file with sound."
                ));
            }
            if let Some(s) = said.short {
                let slow = if s.slow {
                    "short: \"slow\" (played slower, over the clip's length)"
                } else {
                    "a longer file (too short to be slowed down)"
                };
                return Err(format!(
                    "Invalid: {asset} has {} s from there and {item} shows {} s. Give short: \"cut\" (the clip ends with the file) or {slow}.",
                    sec(s.have, v.fps),
                    sec(s.need, v.fps)
                ));
            }
            if plan.ops.is_empty() {
                let on = plan.stopped.and_then(|s| s.track).unwrap_or_default();
                let name = v.track(&on).map_or(on.clone(), |t| t.name.clone());
                return Err(format!("Locked: nothing changed: track {name} is locked. {ASK_FIRST}"));
            }
            Ok((plan, vec![item.clone()]))
        });
        let done = match made.await? {
            Ok(d) => d,
            Err(e) => return Ok(e),
        };
        // The same plan on the same timeline: what it told.
        let Ok((_, said)) = plan(&done.view) else {
            return Ok(json_result(&Value::Object(done.head())));
        };
        let mut out = done.head();
        let set = |o: &&Value| o["op"] == "setItem";
        let mut changed: Vec<&Value> = done
            .plan
            .ops
            .iter()
            .filter(set)
            .map(|o| &o["item"])
            .collect();
        changed.dedup();
        out.insert("changed".into(), json!(changed));
        out.insert("fromSec".into(), json!(sec(said.from, done.view.fps)));
        if !said.taken.is_empty() {
            let gone: Vec<_> = said.taken.iter().map(|t| taken(*t)).collect();
            out.insert("takenOff".into(), json!(gone));
        }
        let mut notes = Vec::new();
        if said.paths {
            notes.push(
                "A drawn mask still moves as it did on the old picture (set_shape_masks)."
                    .to_string(),
            );
        }
        if !said.stayed.is_empty() {
            notes.push(format!(
                "Linked and not changed: {} (the new file has nothing for it, or its track is locked).",
                said.stayed.join(", ")
            ));
        }
        say(&mut out, "note", notes);
        Ok(json_result(&Value::Object(out)))
    }
}
