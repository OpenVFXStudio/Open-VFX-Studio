//! The tools that edit by the words: `cut_range` takes stretches of time (a sentence, a pause) out of the whole video.
use std::collections::BTreeSet;

use ovs_project::cut_range::{cut_ranges, cut_through, merge_ranges};
use ovs_project::{Project, State, parse_json};
use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use super::{ASK_FIRST, Tool, View, find_track, ids_of, say, sec, str_at};
use crate::session::{ToolSession, arg_num, fail, frames, json_result};
use crate::{ClientError, Core};

/// `ranges` in frames, in order, touching ones as one.
fn ranges_of(a: &Map<String, Value>, fps: f64) -> Vec<(i64, i64)> {
    let list = a.get("ranges").and_then(Value::as_array);
    let pair = |r: &Value| {
        let r = r.as_object()?;
        let at = |k: &str| arg_num(r, k).map(|s| frames(s, fps));
        Some((at("startSec")?, at("endSec")?))
    };
    let pairs: Vec<(i64, i64)> = list.into_iter().flatten().filter_map(pair).collect();
    merge_ranges(&pairs)
}

/// The ids of the tracks named, `None` when none are.
fn tracks_of(a: &Map<String, Value>, v: &View) -> Result<Option<Vec<String>>, String> {
    let named = ids_of(a, "tracks");
    let mut out = Vec::new();
    for want in &named {
        let r = find_track(&v.raw, want)?;
        if v.seq.tracks.iter().any(|t| t.id == r.id && t.locked) {
            return Err(format!(
                "Locked: nothing was cut: {} is locked. {ASK_FIRST}",
                r.label()
            ));
        }
        out.push(r.id);
    }
    Ok((!named.is_empty()).then_some(out))
}

impl ToolSession {
    /// The ranges of a cut by the words: each edge at the quietest place near it, as the core hears it. `None` when the
    /// call gives exact seconds.
    async fn word_edges<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Tool<Option<Vec<(i64, i64)>>> {
        let breath = arg_num(a, "breathSec");
        if a.get("words") != Some(&json!(true)) {
            if breath.is_some() {
                return Ok(Err(fail(
                    "Invalid: breathSec is for a cut by the words: add words: true.",
                )));
            }
            return Ok(Ok(None));
        }
        let v = self.view(c, a).await?;
        let tracks = match tracks_of(a, &v) {
            Ok(t) => t,
            Err(e) => return Ok(Err(fail(e))),
        };
        let ranges = ranges_of(a, v.fps);
        let ranges = ranges.iter().map(|r| json!({"start": r.0, "end": r.1}));
        let mut body = json!({"sequence": v.seq.id, "ranges": ranges.collect::<Vec<_>>()});
        if let Some(t) = tracks {
            body["tracks"] = json!(t);
        }
        if let Some(b) = breath {
            body["breath"] = json!(b);
        }
        let got = c
            .request("POST", "/api/audio/cut-edges", Some(&body))
            .await?;
        let list = got["ranges"].as_array().into_iter().flatten();
        let pair = |r: &Value| Some((r["start"].as_i64()?, r["end"].as_i64()?));
        Ok(Ok(Some(list.filter_map(pair).collect())))
    }

    pub(crate) async fn cut_range<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let project: Project = parse_json(self.project(c).await?)
            .map_err(|e| ClientError::Other(format!("the project cannot be read: {e:?}")))?;
        let words = match self.word_edges(c, a).await? {
            Ok(w) => w,
            Err(e) => return Ok(e),
        };
        let cut_at = |v: &View| words.clone().unwrap_or_else(|| ranges_of(a, v.fps));
        let made = self.planned(c, a, &[], |v| {
            let ranges = cut_at(v);
            if ranges.is_empty() {
                return Err(if words.is_some() && a.contains_key("breathSec") {
                    "Invalid: nothing to cut: all of that quiet is needed for the breath. Take a smaller breathSec."
                } else {
                    "Invalid: no range is a frame long: endSec must be after startSec."
                }
                .to_string());
            }
            let tracks = tracks_of(a, v)?;
            let state = State::new(project.clone(), vec![v.seq.clone()]);
            let mut new_id = ovs_project::new_id;
            let plan = cut_ranges(&state, &v.seq.id, &ranges, tracks.as_deref(), words.is_some(), &mut new_id)
                .map_err(|e| format!("{}: {}", e.code, e.message))?;
            if let (true, Some(stop)) = (plan.ops.is_empty(), &plan.stopped) {
                let label = stop.track.as_deref().and_then(|t| v.track(t));
                return Err(format!(
                    "Locked: nothing was cut: a Subject-on-top copy of what lies there is on {}. {ASK_FIRST}",
                    label.map_or_else(String::new, |t| t.label())
                ));
            }
            if plan.ops.is_empty() {
                return Err("Invalid: nothing is there or after it, so there is nothing to cut.".to_string());
            }
            // Edited, not only moved: what it says of these must be what the caller last saw.
            let edited = |o: &&Value| matches!(str_at(o, "op"), "deleteItem" | "trimItem" | "splitItem");
            let about = plan.ops.iter().filter(edited).map(|o| str_at(o, "item").to_string());
            let about: Vec<String> = about.filter(|id| !plan.created.contains(id)).collect();
            Ok((plan, about))
        });
        let done = match made.await? {
            Ok(d) => d,
            Err(e) => return Ok(e),
        };
        let v = &done.view;
        let ids = |ops: &[&str]| -> BTreeSet<&str> {
            let of = done
                .plan
                .ops
                .iter()
                .filter(|o| ops.contains(&str_at(o, "op")));
            of.map(|o| str_at(o, "item")).collect()
        };
        let was = |id: &str| v.items().any(|(_, it)| it.id() == id);
        let shorter: Vec<&str> = ids(&["trimItem", "splitItem"])
            .into_iter()
            .filter(|id| was(id))
            .collect();
        let mut out = done.head();
        out.insert("deleted".into(), json!(ids(&["deleteItem"])));
        out.insert("shorter".into(), json!(shorter));
        out.insert("created".into(), json!(done.created()));
        out.insert("closedSec".into(), json!(sec(-done.plan.shifted, v.fps)));
        if let Some(words) = &words {
            let at =
                |r: &(i64, i64)| json!({"startSec": sec(r.0, v.fps), "endSec": sec(r.1, v.fps)});
            out.insert("cut".into(), words.iter().map(at).collect());
        }
        out.insert("moved".into(), done.moved());
        say(&mut out, "stopped", v.ripple_stopped(&done.plan));
        let ranges = cut_at(v);
        let tracks = tracks_of(a, v).ok().flatten();
        let kept: Vec<String> = v
            .seq
            .tracks
            .iter()
            .zip(&v.tracks)
            .filter(|(t, _)| !t.locked && !cut_through(t, tracks.as_deref()))
            .filter(|(t, _)| {
                let hit =
                    |&(s, e): &(i64, i64)| t.items.iter().any(|it| it.start() < e && it.end() > s);
                ranges.iter().any(hit)
            })
            .map(|(_, r)| r.label())
            .collect();
        let mut note = Vec::new();
        if !kept.is_empty() {
            note.push(format!(
                "Not cut, and still running there: {}.",
                kept.join(", ")
            ));
        }
        note.extend(ranges.first().and_then(|r| v.left_behind(r.0)));
        say(&mut out, "note", note);
        Ok(json_result(&Value::Object(out)))
    }
}
