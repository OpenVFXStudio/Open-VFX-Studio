//! `add_clip`: a file, or the part of it that is asked for or marked, on a track; with `mode` among what lies there already
//! ([`ovs_project::place`], as the studio's Insert and Overwrite).
use ovs_project::place::{PlaceMode, place_clip};
use ovs_project::plan::{Plan, Why};
use ovs_project::{Marks, Project, State, parse_json};
use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use super::{ASK_FIRST, Done, View, find_track, say, sec, str_at};
use crate::session::{
    ToolSession, arg_num, arg_str, changed, fail, frames, json_result, transform,
};
use crate::{ClientError, Core};

/// The new clip item, and the part of the file in seconds when it is the one the user marked.
fn clip_of(a: &Map<String, Value>, p: &Value) -> Result<(Value, Option<Value>), String> {
    let fps = p["fps"].as_f64().unwrap_or(30.0);
    let id = arg_str(a, "asset").unwrap_or_default();
    let Some(asset) = p["assets"].get(&id) else {
        return Err(format!("NotFound: asset {id} not found"));
    };
    let length = asset["durationFrames"].as_i64();
    let (from, to) = (arg_num(a, "inSec"), arg_num(a, "outSec"));
    let marked = serde_json::from_value::<Marks>(asset["marks"].clone())
        .ok()
        .filter(|_| from.is_none() && to.is_none())
        .and_then(|m| m.frames(fps, length?));
    let (from, to) = marked.unwrap_or_else(|| {
        let to = to.map(|s| frames(s, fps)).or(length);
        (from.map_or(0, |s| frames(s, fps)), to.unwrap_or(0))
    });
    if to <= from {
        return Err(
            "Invalid: outSec is required (and must be after inSec) for assets without a duration"
                .into(),
        );
    }
    let mut item = json!({
        "type": "clip", "start": frames(arg_num(a, "startSec").unwrap_or(0.0), fps), "asset": id,
        "in": from, "out": to, "volumeDb": 0, "transform": transform(),
    });
    if a.get("sound") == Some(&Value::Bool(false)) {
        item["audio"] = json!(false);
    }
    let part = marked.map(|(from, to)| json!({ "inSec": sec(from, fps), "outSec": sec(to, fps) }));
    Ok((item, part))
}

/// What an answer says when the marked part was taken.
fn say_part(out: &mut Map<String, Value>, part: Option<Value>, mut note: Vec<String>) {
    if let Some(part) = part {
        out.insert("part".into(), part);
        note.insert(
            0,
            "Only the part of the file the user marked; give inSec and outSec for another.".into(),
        );
    }
    say(out, "note", note);
}

/// The items there were that the plan splits or deletes.
fn cut<'a>(v: &View, plan: &'a Plan) -> Vec<&'a str> {
    let ops = plan.ops.iter();
    let mut ids: Vec<&str> = ops
        .filter(|o| matches!(str_at(o, "op"), "splitItem" | "deleteItem"))
        .map(|o| str_at(o, "item"))
        .filter(|id| v.items().any(|(_, it)| it.id() == *id))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

impl ToolSession {
    pub(crate) async fn add_clip<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let p = self.project(c).await?;
        let (item, part) = match clip_of(a, &p) {
            Ok(it) => it,
            Err(e) => return Ok(fail(e)),
        };
        let mode = match arg_str(a, "mode").as_deref() {
            Some("insert") => PlaceMode::Insert,
            Some("overwrite") => PlaceMode::Overwrite,
            _ => return self.add_free(c, a, item, part).await,
        };
        let project: Project = parse_json(p)
            .map_err(|e| ClientError::Other(format!("the project cannot be read: {e:?}")))?;
        let want = arg_str(a, "track").unwrap_or_default();
        let made = self.planned(c, a, &[], |v| {
            let track = find_track(&v.raw, &want)?;
            let state = State::new(project.clone(), vec![v.seq.clone()]);
            let mut new_id = ovs_project::new_id;
            let plan = place_clip(
                &state,
                &v.seq.id,
                &track.id,
                &item,
                mode,
                true,
                &mut new_id,
            );
            if plan.ops.is_empty() {
                let on = plan.stopped.as_ref().and_then(|s| s.track.as_deref());
                let on = on.and_then(|t| v.track(t)).unwrap_or(&track).label();
                return Err(match plan.stopped.map(|s| s.why) {
                    Some(Why::Locked) => {
                        format!("Locked: nothing was put there: {on} is locked. {ASK_FIRST}")
                    }
                    _ => format!(
                        "Invalid: this cannot be put on {on} there. Use a track of the file's kind."
                    ),
                });
            }
            let about = cut(v, &plan).into_iter().map(str::to_string).collect();
            Ok((plan, about))
        });
        let done = match made.await? {
            Ok(d) => d,
            Err(e) => return Ok(e),
        };
        Ok(json_result(&self.placed_answer(&done, mode, &want, part)))
    }

    /// Without `mode`: only where the track is free.
    async fn add_free<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
        item: Value,
        part: Option<Value>,
    ) -> Result<CallToolResult, ClientError> {
        let seq = self.sequence_arg(c, a).await?;
        let want = a.get("track").cloned().unwrap_or(Value::Null);
        let track = match self.track_of(c, &seq, &want).await? {
            Ok(t) => t,
            Err(e) => return Ok(e),
        };
        let mut extra = track.extra();
        say_part(&mut extra, part, vec![]);
        let op = json!({ "op": "addItem", "sequence": seq, "track": track.id, "item": item });
        self.apply_with(c, a, vec![op], extra).await
    }

    fn placed_answer(
        &self,
        done: &Done,
        mode: PlaceMode,
        want: &str,
        part: Option<Value>,
    ) -> Value {
        let v = &done.view;
        let mut out = match changed(&done.answer) {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        let of = |op: &str, key: &str| -> Vec<Value> {
            let ops = done.plan.ops.iter().filter(|o| o["op"] == op);
            ops.map(|o| o[key].clone()).collect()
        };
        // The clip first, then the second halves that are left of what was split.
        let gone = of("deleteItem", "item");
        let halves = of("splitItem", "rightId");
        let (new, old): (Vec<Value>, Vec<Value>) =
            gone.iter().cloned().partition(|id| halves.contains(id));
        let halves = halves.into_iter().filter(|id| !new.contains(id));
        let made: Vec<Value> = done.created().into_iter().chain(halves).collect();
        out.insert("created".into(), json!(made));
        if let Ok(t) = find_track(&v.raw, want) {
            out.insert("track".into(), t.json());
        }
        let mut stopped = v.ripple_stopped(&done.plan);
        if let Some(s) = done.plan.stopped.as_ref().filter(|s| s.why == Why::Locked) {
            let on = s.track.as_deref().and_then(|t| v.track(t));
            stopped.push(format!(
                "Left as it was, so out of step with the rest now: what belongs to it on {}. {ASK_FIRST}",
                on.map_or_else(String::new, |t| t.label())
            ));
        }
        let mut note = Vec::new();
        if mode == PlaceMode::Insert {
            out.insert("moved".into(), done.moved());
            let clip = done.plan.created.first();
            let at = clip.and_then(|id| done.placed().get(id.as_str()).map(|p| p.1));
            note.extend(at.and_then(|at| v.left_behind(frames(at, v.fps))));
        } else if !old.is_empty() {
            out.insert("deleted".into(), json!(old));
        }
        say(&mut out, "stopped", stopped);
        say_part(&mut out, part, note);
        Value::Object(out)
    }
}
