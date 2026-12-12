//! What a render should tell the user about licences (Decisions 1, 15, 16): the models and add-ons that made the
//! generated media on a sequence's timeline (nested sequences included), read from each asset's `meta.made`
//! snapshot (its model, add-ons and guides; a pipeline's: each declared model): the strictest label, a note for every item that is not plainly
//! commercial, and credit lines.

use std::collections::HashSet;

use ovs_project::State;
use ovs_project::schema::Item;
use serde::Serialize;
use serde_json::Value;

use crate::licence::{self, Label};

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteItem {
    pub name: String,
    pub licence: String,
    pub label: Label,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// Why it is listed: `bfl` (needs a commercial licence from Black Forest Labs), `nc`, or `unknown`.
    pub why: &'static str,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notes {
    pub status: Label,
    pub items: Vec<NoteItem>,
    pub credits: Vec<String>,
}

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Every sequence reachable from `sequence` through nested-sequence items (itself first), each once.
fn reachable(state: &State, sequence: &str) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut order = vec![];
    let mut stack = vec![sequence.to_string()];
    while let Some(id) = stack.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let Some(seq) = state.sequences.get(&id) else {
            continue;
        };
        order.push(id);
        for t in &seq.tracks {
            for it in &t.items {
                if let Item::Sequence(s) = it {
                    stack.push(s.sequence.clone());
                }
            }
        }
    }
    order
}

/// The licence notes for `sequence`: what its generated media (and that of the sequences it nests) was made with.
pub fn licence_notes(state: &State, sequence: &str) -> Notes {
    let mut labels = vec![];
    let mut items: Vec<NoteItem> = vec![];
    let mut credits: Vec<String> = vec![];
    let mut keys: HashSet<(String, Option<String>)> = HashSet::new();
    let mut asset_ids: Vec<&str> = vec![];
    for sid in reachable(state, sequence) {
        for t in &state.sequences[&sid].tracks {
            for it in &t.items {
                if let Item::Clip(c) = it
                    && !asset_ids.contains(&c.asset.as_str())
                {
                    asset_ids.push(&c.asset);
                }
            }
        }
    }
    for aid in asset_ids {
        let Some(made) = state
            .project
            .assets
            .get(aid)
            .and_then(|a| a.meta.get("made"))
        else {
            continue;
        };
        // A pipeline's result (stage 3c) names each model it declared in `models`, each under its own licence; its
        // top carries only the strictest label, so it is not an item itself.
        let mut used = if made.get("pipeline") == Some(&Value::Bool(true)) {
            vec![]
        } else {
            vec![made]
        };
        if let Some(a) = made.get("models").and_then(Value::as_array) {
            used.extend(a.iter());
        }
        if let Some(a) = made.get("addons").and_then(Value::as_array) {
            used.extend(a.iter());
        }
        // The control maps it was guided by (stage 2d): a map keeps its detector's licence (DWPose's is NC).
        if let Some(g) = made.get("guides").and_then(Value::as_array) {
            used.extend(g.iter());
        }
        for u in used {
            if !u.is_object() {
                continue;
            }
            let name = text(u, "modelName")
                .or_else(|| text(u, "name"))
                .unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let lic = text(u, "licence").unwrap_or_default();
            let lic_name = text(u, "licenceName");
            let label = u
                .get("label")
                .and_then(|l| serde_json::from_value::<Label>(l.clone()).ok())
                .unwrap_or_else(|| licence::label(Some(&lic), lic_name.as_deref()));
            labels.push(label);
            let page = text(u, "page");
            if !keys.insert((name.clone(), page.clone())) {
                continue;
            }
            if label.credit {
                credits.push(match &page {
                    Some(p) => format!("{name} — {lic} — {p}"),
                    None => format!("{name} — {lic}"),
                });
            }
            // A commercial item asks nothing of the user but credit: it is not listed.
            let why = if label.use_ == licence::Use::Commercial {
                None
            } else {
                Some(licence::why(Some(&lic), lic_name.as_deref()).unwrap_or("unknown"))
            };
            if let Some(why) = why {
                items.push(NoteItem {
                    name,
                    licence: lic,
                    label,
                    page,
                    why,
                });
            }
        }
    }
    Notes {
        status: licence::strictest(labels),
        items,
        credits,
    }
}
