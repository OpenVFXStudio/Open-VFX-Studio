//! What the open project offers for "save as style" (`GET /api/styles/sources`): everything the agent reads before it
//! drafts a style, gathered read-only. Nothing here is written, and nothing is a secret or a path.
//!
//! `{project: {name, fps, width, height}, made: [{model, modelName, looks: [{id, name}], techniques: [{id, name}],
//! addons: [id], quality, count}], timeline: {scenes, clips, medianClipSec, longestClipSec, captions: [{style, count}],
//! sceneFiles, tracks: [{kind, name, items}]}, conversations: [{id, title, messages: [{role, text, at}]}], edits:
//! [description], runs: [description], comments: [{text, status, resolution}], style: {id, name, version} | null}`.
use std::collections::BTreeMap;
use std::path::Path;

use ovs_project::{CommentStatus, Item};
use serde_json::{Value, json};

use crate::chat::{ChatEntry, ChatHub, EntryRole};
use crate::errors::ApiResult;
use crate::service::ProjectService;

/// The conversations' words (the texts) in one answer stay within this many bytes.
pub const CONVERSATION_BYTES: usize = 200 * 1024;

pub fn gather(home: &Path, svc: &ProjectService, chat: &ChatHub) -> ApiResult<Value> {
    let (_, state) = svc.require()?;
    let p = &state.project;
    let size = state.frame_of(&svc.open_sequence()?);
    let history = svc.history_summary()?;
    let pin = super::routes::pin_view(home, svc);
    let style = if pin.is_null() {
        Value::Null
    } else {
        json!({ "id": pin["id"], "name": pin["name"], "version": pin["version"] })
    };
    Ok(json!({
        "project": { "name": p.name, "fps": p.fps, "width": size.width, "height": size.height },
        "made": made(home, state.project.assets.values().map(|a| &a.meta)),
        "timeline": timeline(&state),
        "conversations": conversations(chat.project_conversations()),
        "edits": history["entries"].as_array().into_iter().flatten()
            .filter(|e| e["undone"] != true)
            .filter_map(|e| e["description"].as_str()).collect::<Vec<_>>(),
        "runs": history["runs"].as_array().into_iter().flatten()
            .filter_map(|r| r["description"].as_str()).collect::<Vec<_>>(),
        "comments": comments(&state),
        "style": style,
    }))
}

/// Every recipe card in the project, grouped by (model, looks, techniques, add-ons, quality) with a count.
fn made<'a>(
    home: &Path,
    metas: impl Iterator<Item = &'a serde_json::Map<String, Value>>,
) -> Vec<Value> {
    let mut rows: BTreeMap<String, (Value, u64)> = BTreeMap::new();
    for meta in metas {
        let Some(card) = meta.get("recipe").filter(|c| c.is_object()) else {
            continue;
        };
        let model = card["model"].as_str().unwrap_or_default();
        let looks: Vec<Value> = card["look"]["id"]
            .as_str()
            .map(|id| {
                let name =
                    crate::looks::store::get(home, id).map_or_else(|| id.to_string(), |l| l.name);
                json!({ "id": id, "name": name })
            })
            .into_iter()
            .collect();
        let techniques: Vec<Value> = card["technique"]["id"]
            .as_str()
            .map(|id| {
                let name = crate::techniques::store::get(home, id)
                    .map_or_else(|| id.to_string(), |t| t.name);
                json!({ "id": id, "name": name })
            })
            .into_iter()
            .collect();
        let mut addons: Vec<&str> = card["addons"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a["id"].as_str())
            .collect();
        addons.sort_unstable();
        addons.dedup();
        let quality = card["quality"].as_str().unwrap_or_default();
        let key = json!([model, looks, techniques, addons, quality]).to_string();
        rows.entry(key)
            .or_insert_with(|| {
                (
                    json!({
                        "model": model, "modelName": card["modelName"], "looks": looks,
                        "techniques": techniques, "addons": addons, "quality": quality,
                    }),
                    0,
                )
            })
            .1 += 1;
    }
    let mut out: Vec<(Value, u64)> = rows.into_values().collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.1));
    out.into_iter()
        .map(|(mut row, count)| {
            row["count"] = json!(count);
            row
        })
        .collect()
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

fn timeline(state: &ovs_project::State) -> Value {
    let project = &state.project;
    let (mut scenes, mut scene_files) = (0u64, Vec::<String>::new());
    let mut clip_secs: Vec<f64> = Vec::new();
    let mut captions: BTreeMap<String, u64> = BTreeMap::new();
    let mut tracks = Vec::new();
    for seq in state.sequences.values() {
        for t in &seq.tracks {
            tracks.push(json!({ "kind": t.kind, "name": t.name, "items": t.items.len() }));
            for it in &t.items {
                match it {
                    Item::Clip(c) => {
                        let fps = project
                            .assets
                            .get(&c.asset)
                            .and_then(|a| a.src_fps)
                            .filter(|f| *f > 0.0)
                            .unwrap_or(project.fps);
                        clip_secs.push(c.len().max(0) as f64 / fps);
                    }
                    Item::Scene(s) => {
                        scenes += 1;
                        if !scene_files.contains(&s.src) {
                            scene_files.push(s.src.clone());
                        }
                    }
                    Item::Caption(c) => *captions.entry(c.style.clone()).or_default() += 1,
                    Item::Sequence(_) | Item::Blur(_) | Item::Adjustment(_) => {}
                }
            }
        }
    }
    clip_secs.sort_by(f64::total_cmp);
    let n = clip_secs.len();
    let median = match n {
        0 => 0.0,
        _ if n % 2 == 1 => clip_secs[n / 2],
        _ => (clip_secs[n / 2 - 1] + clip_secs[n / 2]) / 2.0,
    };
    scene_files.sort();
    json!({
        "scenes": scenes, "clips": n, "medianClipSec": round2(median),
        "longestClipSec": round2(clip_secs.last().copied().unwrap_or(0.0)),
        "captions": captions.into_iter().map(|(style, count)| json!({"style": style, "count": count})).collect::<Vec<_>>(),
        "sceneFiles": scene_files, "tracks": tracks,
    })
}

fn comments(state: &ovs_project::State) -> Vec<Value> {
    state
        .sequences
        .values()
        .flat_map(|s| &s.comments)
        .map(|c| {
            let status = match c.status {
                CommentStatus::Pending => "pending",
                CommentStatus::Sent => "sent",
                CommentStatus::Resolved => "resolved",
            };
            json!({ "text": c.text, "status": status, "resolution": c.resolution })
        })
        .collect()
}

/// The user's and the agent's words only, newest conversation first, whole messages with the newest kept, the texts
/// together within [`CONVERSATION_BYTES`]. A conversation with nothing left is left out.
fn conversations(all: Vec<(String, String, Vec<ChatEntry>)>) -> Vec<Value> {
    let mut left = CONVERSATION_BYTES;
    let mut out = Vec::new();
    'all: for (id, title, entries) in all {
        let words: Vec<&ChatEntry> = entries
            .iter()
            .filter(|e| matches!(e.role, EntryRole::User | EntryRole::Agent))
            .collect();
        let mut kept: Vec<Value> = Vec::new();
        let mut full = false;
        for e in words.iter().rev() {
            if e.text.len() > left {
                full = true;
                break;
            }
            left -= e.text.len();
            let role = if e.role == EntryRole::User {
                "user"
            } else {
                "agent"
            };
            kept.push(json!({ "role": role, "text": e.text, "at": e.at }));
        }
        kept.reverse();
        if !kept.is_empty() {
            out.push(json!({ "id": id, "title": title, "messages": kept }));
        }
        if full {
            break 'all;
        }
    }
    out
}
