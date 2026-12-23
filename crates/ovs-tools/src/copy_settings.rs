//! `copy_settings`: what one clip has, put on others ([`ovs_project::settings`], the studio's Paste settings).
use ovs_project::settings::{Setting, SettingsFrom, paste_settings, settings_of};
use ovs_project::{AssetKind, Item};
use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use super::{ASK_FIRST, View, ids_of, say, with_partners};
use crate::session::{ToolSession, arg_num, arg_str, fail, frames, json_result};
use crate::{ClientError, Core};

/// What an edit of the settings needs to know of a file: its kind and whether it has sound.
fn asset_in(v: &View, id: &str) -> Option<(AssetKind, bool)> {
    let a = v.assets.get(id)?;
    let kind = serde_json::from_value(a["kind"].clone()).ok()?;
    Some((kind, a["hasAudio"] == true))
}

/// The copied clip and what is linked to it, each read at frame `at` of the sequence.
fn copied(v: &View, ids: &[String], at: Option<i64>) -> Vec<SettingsFrom> {
    let one = |id: &String| {
        let (row, it) = v.items().find(|(_, it)| it.id() == id)?;
        Some(SettingsFrom {
            item: it.clone(),
            track: v.seq.tracks[row].kind,
            at: at.map(|f| f - it.start()),
        })
    };
    ids.iter().filter_map(one).collect()
}

impl ToolSession {
    pub(crate) async fn copy_settings<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let from = arg_str(a, "from").unwrap_or_default();
        let to: Vec<String> = ids_of(a, "to")
            .into_iter()
            .filter(|id| *id != from)
            .collect();
        if to.is_empty() {
            return Ok(fail("Invalid: to names the other clips to give it to."));
        }
        let asked: Vec<Setting> = ids_of(a, "what")
            .iter()
            .filter_map(|n| Setting::named(n))
            .collect();
        let keys = a.get("keys") != Some(&Value::Bool(false));
        // The clip itself first, then its partner: a part both have is the clip's.
        let sources = |v: &View| {
            let mut ids = vec![from.clone()];
            let linked = with_partners(a, &v.seq, &ids);
            ids.extend(linked.into_iter().filter(|id| *id != from));
            copied(v, &ids, arg_num(a, "atSec").map(|s| frames(s, v.fps)))
        };
        let parts = |v: &View, sources: &[SettingsFrom]| -> Vec<Setting> {
            if !asked.is_empty() {
                return asked.clone();
            }
            let has = settings_of(sources, &|id| asset_in(v, id));
            let has = has.into_iter().map(|(part, _)| part);
            has.filter(|part| *part != Setting::Speed).collect()
        };
        let named: Vec<String> = std::iter::once(&from).chain(&to).cloned().collect();
        let made = self.planned(c, a, &named, |v| {
            let sources = sources(v);
            let item = &sources[0].item;
            if matches!(item, Item::Caption(_) | Item::Blur(_) | Item::Sequence(_)) {
                return Err(format!("Invalid: {from} is no clip, scene or adjustment clip."));
            }
            if sources[0].at.is_some_and(|at| !(0..item.end() - item.start()).contains(&at)) {
                return Err(format!("Invalid: atSec is not inside {from}."));
            }
            let what = parts(v, &sources);
            if what.is_empty() {
                return Err(format!(
                    "Invalid: {from} has no settings of its own to give. Name parts in what to take them off the others."
                ));
            }
            let (free, locked) = v.unlocked(&with_partners(a, &v.seq, &to));
            if free.is_empty() {
                return Err(format!(
                    "Locked: nothing changed: {}. {ASK_FIRST}",
                    locked.join(", ")
                ));
            }
            let plan = paste_settings(&v.seq, &sources, &free, &what, keys, &|id| asset_in(v, id));
            if plan.ops.is_empty() {
                let what: Vec<_> = what.iter().map(|p| p.as_str()).collect();
                return Err(format!(
                    "Invalid: nothing changed: none of these can have {}.",
                    what.join(", ")
                ));
            }
            Ok((plan, free))
        });
        let done = match made.await? {
            Ok(d) => d,
            Err(e) => return Ok(e),
        };
        let v = &done.view;
        let sources = sources(v);
        let mut out = done.head();
        let given: Vec<_> = parts(v, &sources).iter().map(|p| p.as_str()).collect();
        out.insert("parts".into(), json!(given));
        let changed: Vec<&Value> = done.plan.ops.iter().map(|o| &o["item"]).collect();
        out.insert("changed".into(), json!(changed));
        let (_, locked) = v.unlocked(&with_partners(a, &v.seq, &to));
        let mut stopped = Vec::new();
        if !locked.is_empty() {
            stopped.push(format!("Not changed: {}. {ASK_FIRST}", locked.join(", ")));
        }
        let missed: Vec<&str> = to
            .iter()
            .map(String::as_str)
            .filter(|id| !changed.contains(&&json!(id)))
            .filter(|id| !locked.iter().any(|l| l.split(' ').next() == Some(id)))
            .collect();
        if !missed.is_empty() {
            stopped.push(format!(
                "{} can have none of these parts.",
                missed.join(", ")
            ));
        }
        say(&mut out, "stopped", stopped);
        Ok(json_result(&Value::Object(out)))
    }
}
