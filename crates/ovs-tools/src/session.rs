//! One agent's tool calls (port of `packages/mcp/src/tools.ts`): times arrive as seconds (`*Sec`) and become
//! frames at the project fps; edits carry the actor, the run and the versions this session last saw. Written against
//! [`Core`], so the MCP server (over HTTP) and the core itself (a chain, in process) run the same tools.
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use ovs_project::effect_page::EffectHeader;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use rmcp::model::{CallToolResult, ContentBlock, Tool};
use serde_json::{Map, Value, json};

use crate::answers::{project_summary, short_job};
use crate::models::{Unread, told};
use crate::schema::validate;
use crate::subtitles::is_subtitles;
use crate::timeline::{
    add_seconds, add_tags, at_sec, blur_track, caption_track, chapters_told, locked_track_text,
    new_track, size_of,
};
use crate::{ClientError, Core, CoreError};

/// What an agent is told when the user has pressed Stop in OVS.
pub const STOPPED_TEXT: &str = "The user pressed Stop in OVS. Stop editing, say what you had done, and wait for the \nuser. They resume agents with 'Allow again' in OVS.";

pub const STALE_TEXT: &str =
    "The user changed or is holding this item; call get_timeline and try again.";

/// What an agent should do about what a crash left (the `next` of get_recovery).
fn recovery_next(v: &Value) -> String {
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    let mut out = Vec::new();
    for r in list("runs") {
        let steps = r["steps"].as_array().map_or(0, Vec::len);
        out.push(format!(
            "The run \"{}\" ({}) was interrupted by a crash after {steps} step(s). Check the timeline (get_timeline), then \
             finish it and call end_run with that id, or take it back with undo_run. Tell the user which.",
            r["description"].as_str().unwrap_or(""),
            r["id"].as_str().unwrap_or(""),
        ));
    }
    for r in list("renders") {
        out.push(format!(
            "A render to {} stopped at {}%. Rendering to the same file again reuses the finished parts; ask the user \
             before you start it.",
            r["outFile"].as_str().unwrap_or(""),
            (r["progress"].as_f64().unwrap_or(0.0) * 100.0).round(),
        ));
    }
    for r in list("recordings") {
        let sources: Vec<&str> = r["sources"]
            .as_array()
            .map(|s| s.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        out.push(format!(
            "A recording ({}) in {} was cut off before it was saved; what was recorded is kept. Tell the user they can \
             put it on the timeline or delete it in OVS's recovery notice.",
            sources.join(", "),
            r["dir"].as_str().unwrap_or(""),
        ));
    }
    for r in list("restored") {
        if r["to"] == "asItIs" {
            out.push(format!(
                "A save of the project was cut off (a power cut can do this) and could not be finished: the project \
                 opened as its files are, and the last edits may be missing. The list of that save is kept as {}. \
                 Check the timeline (get_timeline) and tell the user.",
                r["kept"].as_str().unwrap_or(""),
            ));
            continue;
        }
        out.push(format!(
            "The project file {} was damaged (a power cut can do this) and was put back {}. The damaged file is kept as \
             {}. Check the timeline (get_timeline) and tell the user.",
            r["file"].as_str().unwrap_or(""),
            if r["to"] == "lastSave" {
                "from the project's history, with every edit in it"
            } else {
                "as it was when the project was last opened; later edits are lost"
            },
            r["kept"].as_str().unwrap_or(""),
        ));
    }
    if let Some(c) = list("crashes").first() {
        out.push(format!(
            "OVS crashed ({}). A crash report was saved on this computer: {}.",
            c["message"].as_str().unwrap_or(""),
            c["file"].as_str().unwrap_or(""),
        ));
    }
    if out.is_empty() {
        "Nothing to recover: carry on.".to_string()
    } else {
        out.join(" ")
    }
}

/// The served tool list: `[{name, description, inputSchema}]`.
pub static TOOLS_JSON: LazyLock<Vec<Value>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("tools.json")).expect("tools.json is a JSON array")
});

/// [`TOOLS_JSON`] as rmcp tools.
pub fn tool_list() -> Vec<Tool> {
    TOOLS_JSON
        .iter()
        .map(|t| serde_json::from_value(t.clone()).expect("tools.json entries are MCP tools"))
        .collect()
}

/// What `set_keys` can key: the transform's numbers, the colour block, the volume and a clip's speed (its schema's
/// enum, in order).
const KEYABLE: [&str; 32] = [
    "transform.x",
    "transform.y",
    "transform.scale",
    "transform.scaleX",
    "transform.scaleY",
    "transform.rotation",
    "transform.opacity",
    "transform.anchorX",
    "transform.anchorY",
    "transform.cropLeft",
    "transform.cropRight",
    "transform.cropTop",
    "transform.cropBottom",
    "color.exposure",
    "color.contrast",
    "color.saturation",
    "color.temperature",
    "color.vibrance",
    "color.liftR",
    "color.liftG",
    "color.liftB",
    "color.gammaR",
    "color.gammaG",
    "color.gammaB",
    "color.gainR",
    "color.gainG",
    "color.gainB",
    "color.lutStrength",
    "color.pickRange",
    "color.pickEdge",
    "volumeDb",
    "speed",
];

/// `(effect id, setting)` of `set_keys`'s other form of property, a number setting of an effect page on the clip
/// (`effects.<id>.<setting>`, its schema's pattern `^effects\.[^.]+\.[A-Za-z_][A-Za-z0-9_]{0,39}$`), or `None`.
fn effect_property(p: &str) -> Option<(&str, &str)> {
    let (id, name) = p.strip_prefix("effects.")?.split_once('.')?;
    let mut chars = name.chars();
    let setting = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.len() <= 40;
    (!id.is_empty() && setting).then_some((id, name))
}

/// The settings `add_effect` and `set_effect` take for a built-in look.
const PRESET_SETTINGS: [&str; 6] = ["atSec", "lengthSec", "strength", "speed", "seed", "color"];

/// What `add_effect`'s `effect` can be, for refusals.
const EFFECT_FORMS: &str = "effect is a built-in look (shake, zoomPunch, pushIn or flash) or an effect page: \
     builtin:<name>, kept:<id> or a page of this project (effects/<name>.html); list_effects lists the pages.";

fn schema_of(name: &str) -> Option<&'static Value> {
    TOOLS_JSON
        .iter()
        .find(|t| t["name"] == name)
        .map(|t| &t["inputSchema"])
}

/// `encodeURIComponent`.
const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

pub fn enc(s: &str) -> String {
    utf8_percent_encode(s, COMPONENT).to_string()
}

fn ok_result(content: Vec<ContentBlock>) -> CallToolResult {
    let mut r = CallToolResult::success(content);
    r.is_error = None;
    r
}

fn text(t: impl Into<String>) -> CallToolResult {
    ok_result(vec![ContentBlock::text(t)])
}

/// JSON for a person to read, as the terminal's `--json` prints it (`JSON.stringify(v, null, 2)`).
pub fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// JSON in an agent's answer, without line breaks and indents: they made more than half of a long timeline's characters
/// (200 clips: 82,800 with them, 38,900 without), which the agent pays for and its app cuts off.
pub(crate) fn compact(v: &Value) -> String {
    v.to_string()
}

pub(crate) fn json_result(v: &Value) -> CallToolResult {
    text(compact(v))
}

/// A scene path as write_scene and add_scene take it: a bare name ("title.tsx") is the file under scenes/. Absolute
/// paths go through unchanged so the core rejects them.
fn scene_path(arg: &str) -> String {
    let rel = arg.replace('\\', "/");
    if rel.starts_with("scenes/") || rel.starts_with('/') || rel.contains(':') {
        rel
    } else {
        format!("scenes/{rel}")
    }
}

/// What an install tool says: the job; OVS's refusal (409) in its own words; or, when OVS asked the user to approve
/// it, that it is waiting for them (not a failure: the agent should tell the user and go on).
fn install_answer(r: Result<Value, ClientError>) -> Result<CallToolResult, ClientError> {
    match r {
        Ok(job) => Ok(json_result(&short_job(job))),
        Err(ClientError::Core(e)) if e.code == "NeedsApproval" => Ok(json_result(
            &json!({ "waitingForUser": true, "message": e.message }),
        )),
        // OVS sends the user somewhere (an account to connect, terms to accept): the agent gets the code, the page
        // and the settings section too, and the message says where to go.
        Err(ClientError::Core(e)) if e.status == 409 && e.link.is_some() => {
            let (url, settings) = e
                .link
                .as_deref()
                .map(|l| (l.url.clone(), l.settings.clone()))
                .unwrap_or_default();
            let message = match &url {
                Some(u) => format!("{} Open {u}", e.message),
                None => e.message.clone(),
            };
            Ok(fail(
                json!({ "error": e.code, "message": message, "url": url, "settings": settings })
                    .to_string(),
            ))
        }
        Err(ClientError::Core(e)) if e.status == 409 => Ok(fail(e.message)),
        Err(e) => Err(e),
    }
}

/// The core route and body of a VFX tool: the tool's arguments, the agent as the actor, and its run.
fn vfx_request(
    name: &str,
    a: &Map<String, Value>,
    actor: &Value,
    run: Option<&str>,
) -> (&'static str, Value) {
    let path = match name {
        "make_mask" => "/api/vfx/mask",
        "set_mask" => "/api/vfx/mask/set",
        "subject_on_top" => "/api/vfx/subject-on-top",
        "replace_background" => "/api/vfx/replace-background",
        "upscale_clip" => "/api/vfx/upscale",
        _ => "/api/vfx/remove-object",
    };
    let mut body = Value::Object(a.clone());
    body.as_object_mut().map(|o| o.remove("runId"));
    body["actor"] = actor.clone();
    if let Some(r) = run {
        body["runId"] = json!(r);
    }
    (path, body)
}

/// The core route and body of a control-map tool (stage 2d): the tool's arguments, the agent as the actor, its run.
fn control_request(
    name: &str,
    a: &Map<String, Value>,
    actor: &Value,
    run: Option<&str>,
) -> (&'static str, Value) {
    let path = if name == "set_pose" {
        "/api/controls/pose"
    } else {
        "/api/controls/make"
    };
    let mut body = Value::Object(a.clone());
    body.as_object_mut().map(|o| o.remove("runId"));
    body["actor"] = actor.clone();
    if let Some(r) = run {
        body["runId"] = json!(r);
    }
    (path, body)
}

/// What an edit changed, from the core's `/api/ops` answer: the items touched (with their new versions), the new
/// revision, the history entry, and `created`: the ids of what the edit made (new items, tracks, markers, comments,
/// assets, the right part of a split), from the applied ops the core sends back with the ids it filled in. Not the
/// applied ops themselves, which repeat whole items.
pub(crate) fn changed(r: &Value) -> Value {
    let mut out = Map::new();
    for k in ["touched", "rev", "entryId"] {
        if let Some(v) = r.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    let created: Vec<Value> = r["ops"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .filter_map(|op| {
            let id = match op["op"].as_str()? {
                "addTrack" => &op["id"],
                "addItem" => &op["item"]["id"],
                "splitItem" => &op["rightId"],
                "addMarker" => &op["marker"]["id"],
                "addComment" => &op["comment"]["id"],
                "addAsset" => &op["asset"]["id"],
                "addSequence" => &op["sequence"]["id"],
                _ => return None,
            };
            id.as_str().map(|s| json!(s))
        })
        .collect();
    out.insert("created".into(), Value::Array(created));
    Value::Object(out)
}

/// OpenPose-18's joints in order, as the agent names them: right and left are the person's own (a person facing
/// the camera has their right wrist on the picture's left).
pub const JOINTS: [&str; 18] = [
    "nose",
    "neck",
    "right_shoulder",
    "right_elbow",
    "right_wrist",
    "left_shoulder",
    "left_elbow",
    "left_wrist",
    "right_hip",
    "right_knee",
    "right_ankle",
    "left_hip",
    "left_knee",
    "left_ankle",
    "right_eye",
    "left_eye",
    "right_ear",
    "left_ear",
];

/// A pose as `get_control_map` shows it: each person's body joints by name (`[x, y]` in 0–1, or null), and
/// `"kept"` for DWPose hands and face (not edited by name; `set_pose` keeps them).
fn named_pose(pose: &Value) -> Value {
    let people: Vec<Value> = pose["people"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .map(|p| {
            let joints: Map<String, Value> = JOINTS
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    (
                        (*n).to_string(),
                        p["body"].get(i).cloned().unwrap_or(Value::Null),
                    )
                })
                .collect();
            let mut out = json!({ "joints": joints });
            for k in ["hands", "face"] {
                if p.get(k).is_some_and(|v| !v.is_null()) {
                    out[k] = json!("kept");
                }
            }
            out
        })
        .collect();
    json!({ "width": pose["width"], "height": pose["height"], "people": people })
}

/// A point the agent gave: `[x, y]` with both in 0–1, or null.
fn point(v: &Value, at: &str) -> Result<Value, String> {
    match v {
        Value::Null => Ok(Value::Null),
        Value::Array(a)
            if a.len() == 2
                && a.iter()
                    .all(|x| x.as_f64().is_some_and(|x| (0.0..=1.0).contains(&x))) =>
        {
            Ok(v.clone())
        }
        _ => Err(format!(
            "{at}: a joint is [x, y] with x and y from 0 to 1 of the picture (0, 0 is the top left), or null when it is out of sight."
        )),
    }
}

/// The pose `set_pose` sends to the core, from what the agent gave and the map's pose now (`current`). `people[i]`
/// is the map's person i: `{joints: {name: [x, y] | null}}` (joints left out stay where they are; null takes one
/// away), `{body: [18 points]}` (the whole body), `{}` (unchanged), or `null` / `{"remove": true}` (that person is
/// taken away). People past the end of the list stay as they are; an entry past the map's last person adds one. A
/// person's hands and face (DWPose) stay with that person unless given. The size is left to the core (the map's own).
fn agent_pose(given: &Value, current: Option<&Value>) -> Result<Value, String> {
    let people = given["people"].as_array().ok_or_else(|| {
        "pose.people is the list of people, as get_control_map shows them: [{\"joints\": {\"right_wrist\": [x, y]}}, ...]".to_string()
    })?;
    let now: &[Value] = current
        .and_then(|c| c["people"].as_array())
        .map(|a| a.as_slice())
        .unwrap_or_default();
    let mut out = Vec::with_capacity(people.len().max(now.len()));
    for i in 0..people.len().max(now.len()) {
        let at = format!("pose.people[{i}]");
        let was = now.get(i);
        let p = match people.get(i) {
            // Not mentioned: as it is.
            None => {
                if let Some(w) = was {
                    out.push(w.clone());
                }
                continue;
            }
            Some(Value::Null) => continue,
            Some(Value::Object(p)) if p.get("remove") == Some(&json!(true)) => continue,
            Some(Value::Object(p)) => p,
            Some(_) => {
                return Err(format!(
                    "{at} is {{\"joints\": {{...}}}}, {{\"body\": [...]}}, {{}} (unchanged) or null (take this person away)"
                ));
            }
        };
        let mut body: Vec<Value> = match p.get("body") {
            Some(Value::Array(b)) if b.len() == 18 => b
                .iter()
                .enumerate()
                .map(|(j, v)| point(v, &format!("{at}.body[{j}] ({})", JOINTS[j])))
                .collect::<Result<_, _>>()?,
            Some(_) => {
                return Err(format!(
                    "{at}.body is 18 points in OpenPose order ({}); or give joints by name instead",
                    JOINTS.join(", ")
                ));
            }
            None => (0..18)
                .map(|j| {
                    was.and_then(|w| w["body"].get(j))
                        .cloned()
                        .unwrap_or(Value::Null)
                })
                .collect(),
        };
        if let Some(joints) = p.get("joints") {
            let joints = joints.as_object().ok_or_else(|| {
                format!("{at}.joints is an object of joint names: {{\"right_wrist\": [x, y]}}")
            })?;
            for (name, v) in joints {
                let j = JOINTS.iter().position(|n| n == name).ok_or_else(|| {
                    format!(
                        "{at}.joints.{name} is not a joint. The joints are: {}",
                        JOINTS.join(", ")
                    )
                })?;
                body[j] = point(v, &format!("{at}.joints.{name}"))?;
            }
        }
        let mut person = json!({ "body": body });
        for k in ["hands", "face"] {
            match p.get(k) {
                Some(v) if !v.is_string() => person[k] = v.clone(),
                _ => {
                    if let Some(v) = was.and_then(|w| w.get(k)).filter(|v| !v.is_null()) {
                        person[k] = v.clone();
                    }
                }
            }
        }
        out.push(person);
    }
    Ok(json!({ "people": out }))
}

/// A control job as the agent gets it: the job's `id`, `kind` and `state` (so a `run_chain` step waits for it, as
/// for any job) and what to do next; not the whole job record.
fn job_answer(job: &Value, next: &str) -> Value {
    json!({
        "id": job["id"], "kind": job["kind"], "state": job["state"],
        "next": format!("Wait with get_job({{\"id\": {}, \"waitSec\": 60}}); {next}", job["id"]),
    })
}

/// `{jobs: [job]}` for the agent: the first as `{id, kind, state, next}` and, of several, `jobs` with every id. None when
/// there is no job.
fn several_jobs(v: &Value) -> Option<Value> {
    let jobs = v["jobs"].as_array()?;
    let mut out = job_answer(
        jobs.first()?,
        "its result is the new asset (a picture or video, undoable); look at it with get_frame or add_clip.",
    );
    if jobs.len() > 1 {
        let ids: Value = jobs.iter().map(|j| j["id"].clone()).collect();
        out["next"] = json!(format!(
            "{} jobs started (id is the first, jobs has every id): get_job({{\"ids\": {ids}, \"waitSec\": 120}}) answers with \
             all of them together; each result is a new asset, undoable on its own.",
            jobs.len(),
        ));
        out["jobs"] = ids;
    }
    Some(out)
}

/// A Make again's answer for the agent: the first job as `{id, kind, state, next}` (so a `run_chain` step waits for
/// it) and, when it started several ("more"), `jobs` with every id; `notExact` when parts ran on other versions.
fn again_answer(v: &Value) -> Option<Value> {
    let mut out = several_jobs(v)?;
    // A 3a card's is {part: variant}; a pipeline's or technique's result's {model: {part: variant}}.
    if let Some(n) = v.get("notExact").filter(|n| n.is_object()) {
        out["notExact"] = n.clone();
    }
    // A technique's result: the version whose code ran, and what to tell the user when it is gone.
    if let Some(t) = v.get("technique").filter(|t| t.is_object()) {
        out["technique"] = t.clone();
        let tell = technique_tell(t);
        if !tell.is_empty() {
            out["tell"] = json!(tell);
        }
    }
    Some(out)
}

/// A look as the agent reads it: the record without its preview, timestamps and picture file names, with the
/// versions kept, the project's pin and what to do about it. When the project pins an older version (`pinned`), its
/// ingredients are shown: what this project's generations use, as the studio shows people.
fn look_entry(l: &Value) -> Value {
    let id = l["id"].as_str().unwrap_or_default();
    if l["deleted"] == true {
        return json!({
            "id": id, "deleted": true, "pin": l["pin"],
            "next": format!(
                "The user deleted {id}, so generate can no longer use it in this project: generate without look, or \
                 save a new look with save_look."
            ),
        });
    }
    let used = l.get("pinned").filter(|p| p.is_object()).unwrap_or(l);
    let mut out = json!({
        "id": id, "name": l["name"], "version": l["version"], "model": used["model"],
        "addons": used["addons"], "style": used["style"], "defaults": used["defaults"],
        "pin": l["pin"], "updateAvailable": l["updateAvailable"], "familyChanged": l["familyChanged"],
    });
    if l["versions"].is_array() {
        out["versions"] = l["versions"].clone();
    }
    out["references"] = Value::Array(
        used["references"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                let mut x = json!({ "kind": r["kind"] });
                if r["addon"].is_string() {
                    x["addon"] = r["addon"].clone();
                }
                x
            })
            .collect(),
    );
    let mut next = Vec::new();
    if !std::ptr::eq(used, l) {
        next.push(format!(
            "This project uses version {} of {id} (its ingredients are shown here); version {} is the newest.",
            used["version"], l["version"]
        ));
    }
    if l["updateAvailable"] == true {
        next.push(format!(
            "A newer version of {id} exists: update_look({{\"look\": \"{id}\"}}) moves this project to it (new generations only; the user may want to \
             know)."
        ));
    }
    if l["familyChanged"] == true {
        next.push("The model changed since this project started using the look: results may differ; tell the user.".to_string());
    }
    if !next.is_empty() {
        out["next"] = json!(next.join(" "));
    }
    out
}

/// What the agent tells the user about a generation with a look: one sentence per thing the look did or could not.
fn look_tell(look: &Value) -> Vec<String> {
    let mut tell = Vec::new();
    let id = look["id"].as_str().unwrap_or_default();
    if let Some(n) = look["note"].as_str() {
        tell.push(n.to_string());
    }
    if let Some(w) = look["without"].as_array().filter(|w| !w.is_empty()) {
        let ids: Vec<&str> = w.iter().filter_map(Value::as_str).collect();
        tell.push(format!(
            "The look {id} ran without {} (missing or not fitting here), so the result differs from the look's own.",
            ids.join(", ")
        ));
    }
    if let Some(n) = look["notExact"].as_object().filter(|n| !n.is_empty()) {
        let parts: Vec<String> = n
            .iter()
            .map(|(part, v)| format!("{part} {}", v.as_str().unwrap_or_default()))
            .collect();
        tell.push(format!(
            "The project's pinned model versions were not all installed ({}), so this ran on the best installed ones: \
             the result is not exact.",
            parts.join(", ")
        ));
    }
    if look["familyChanged"] == true {
        tell.push(format!(
            "The model changed since this project started using the look {id}: the result may differ from earlier ones."
        ));
    }
    if let Some(n) = look["notes"].as_array() {
        tell.extend(n.iter().filter_map(Value::as_str).map(str::to_string));
    }
    tell
}

/// A look generation's answer: the job as `{id, kind, state, next}` (a `run_chain` step waits for it), what the look
/// did, and what to tell the user.
fn look_generate_answer(job: &Value) -> Value {
    let mut out = job_answer(
        job,
        "its result is the new asset (a picture or video, undoable); look at it with get_frame or add_clip.",
    );
    let look = &job["look"];
    out["look"] = look.clone();
    let tell = look_tell(look);
    if !tell.is_empty() {
        out["tell"] = json!(tell);
    }
    out
}

/// What a refused look call means and what to do next, for the agent (the core's message first).
fn look_refusal(e: &CoreError) -> String {
    let next = match e.code.as_str() {
        "LookNotFound" => "See list_looks for the look ids.",
        "LookDeleted" => {
            "The user deleted it: generate without look, or save a new look with save_look."
        }
        // The core's message says what to do already (not twice).
        "LookOtherModel" if e.message.contains("leave model out") => return e.message.clone(),
        "LookOtherModel" => {
            "A look belongs to one model: leave model out to use the look's, or generate without the look."
        }
        "ModelNotInstalled" => {
            "Install the look's model with install_model (find_models for a Hugging Face one), or generate \
             without the look or with another model."
        }
        "LookAddonMissing" => {
            "Install the add-on with install_addon (find_addons), or ask the user whether to run without it and \
             then call generate again with withoutMissing: true."
        }
        "LookPictureMissing" => {
            "The look's picture is gone from its folder: save the look again with save_look (overwrite: true, \
             after asking the user), or generate without the look."
        }
        "LookExists" => {
            "Give another name, or ask the user whether to replace it and call save_look again with overwrite: true \
             (that saves its next version and keeps the old one)."
        }
        "LookNotPinned" => {
            "This project has not used the look yet: generate with it (its first generation uses the newest version)."
        }
        "PipelineCard" => {
            "Call save_technique with from: {asset} instead (a technique keeps the pipeline's code and a form for \
             its inputs)."
        }
        _ => return e.message.clone(),
    };
    format!("{} {next}", e.message)
}

/// What a refused pipeline run means and what to do next, for the agent (the core's message first). Also the
/// refusals a technique's run shares with it (its models, add-ons and asset inputs).
fn pipeline_refusal(e: &CoreError) -> String {
    let next = match e.code.as_str() {
        // The core's message names the install already (not twice).
        "ModelNotInstalled" if e.message.contains("install_model") => return e.message.clone(),
        "ModelNotInstalled" => {
            "Install it with install_model (list_models shows what is installed; a Hugging Face model: \
             get_guide(\"bring-models-in\")), or use a model that is installed."
        }
        "AddonMissing" => {
            "Install it with install_addon (find_addons), or leave it out of addons and out of the code."
        }
        "AddonDoesNotFit" => {
            "Declare only add-ons made for one of the declared models: list_addons(family) shows what fits each \
             (detectors and models your agent made take none)."
        }
        "UnknownAsset" => {
            "An input asset is {\"asset\": \"<id>\"} with an asset id of the open project (list_assets; import_media \
             for a file)."
        }
        "PipelineTooLong" => "Code is at most 64 KiB: make it shorter.",
        _ => return e.message.clone(),
    };
    format!("{} {next}", e.message)
}

/// What a refused technique call means and what to do next, for the agent (the core's message first).
/// `TechniqueNeedsModels` is said by `run_technique` itself, with each install.
fn technique_refusal(e: &CoreError) -> String {
    let next = match e.code.as_str() {
        "TechniqueNotFound" => {
            "See list_techniques: each technique's id and name (either one names it).".to_string()
        }
        "TechniqueDeleted" => "The user deleted it: write a pipeline (run_pipeline) and save it with \
                               save_technique; make_again still works on its results."
            .to_string(),
        "TechniqueCodeMissing" => "Its folder is damaged: when a newer version exists, update_technique moves this \
                                   project to it; else ask the user to save it again (save_technique with \
                                   overwrite: true)."
            .to_string(),
        "TechniqueNotPinned" => {
            "This project has not run it yet: run_technique uses the newest version on its first run.".to_string()
        }
        "CardInvalid" => "Its recipe card was changed by hand, so its code cannot be trusted as the run's: \
                          write the pipeline again with run_pipeline, or save it from code (save_technique with \
                          code and models)."
            .to_string(),
        "TechniqueExists" => "Give another name, or ask the user whether to replace it and call save_technique \
                              again with overwrite: true (that saves its next version and keeps the old ones)."
            .to_string(),
        // `... needs <Label> (<input>).`: the input's id is the last thing in brackets.
        "MissingInput" => {
            let input = e
                .message
                .rsplit_once('(')
                .and_then(|(_, r)| r.split_once(')'))
                .map(|(id, _)| id.to_string())
                .unwrap_or_else(|| "<input>".to_string());
            format!(
                "Give inputs.{input} (list_techniques shows the form: each input's id, type and whether it is \
                 required)."
            )
        }
        "UnknownAsset" => "An asset input takes an asset id of the open project (list_assets; import_media for a \
                           file)."
            .to_string(),
        _ => return pipeline_refusal(e),
    };
    format!("{} {next}", e.message)
}

/// The id of technique `given` in `listed` (`GET /api/techniques`): an id as it is, else a name (exact, case and
/// spaces around ignored; one kept here before a deleted one this project still pins). `Err` says which ids share the
/// name when it is not one technique's. A name no technique has goes on as an id (the core then says it is not there).
fn technique_id(listed: &[Value], given: &str) -> Result<String, String> {
    if listed.iter().any(|t| t["id"] == json!(given)) {
        return Ok(given.to_string());
    }
    let key = given.trim().to_lowercase();
    let named: Vec<&Value> = listed
        .iter()
        .filter(|t| {
            t["name"]
                .as_str()
                .is_some_and(|n| n.trim().to_lowercase() == key)
        })
        .collect();
    let kept: Vec<&Value> = named
        .iter()
        .copied()
        .filter(|t| t["deleted"] != true)
        .collect();
    let one = match (kept.as_slice(), named.as_slice()) {
        ([t], _) | ([], [t]) => t,
        ([], []) => return Ok(given.to_string()),
        _ => {
            let ids: Vec<String> = named
                .iter()
                .map(|t| {
                    let id = t["id"].as_str().unwrap_or_default();
                    if t["deleted"] == true {
                        format!("{id} (deleted)")
                    } else {
                        id.to_string()
                    }
                })
                .collect();
            return Err(format!(
                "Several techniques are named {}: {}. Give the one you mean by its id.",
                given.trim(),
                ids.join(", ")
            ));
        }
    };
    Ok(one["id"].as_str().unwrap_or(given).to_string())
}

/// What to call to install each of a technique's `missing` items (`{id, kind, name, verified}`): a verified model
/// or add-on by id, another one found first.
fn install_hints(missing: &Value) -> Vec<String> {
    missing
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            let id = m["id"].as_str().unwrap_or_default();
            let name = m["name"].as_str().unwrap_or(id);
            match (m["kind"].as_str(), m["verified"] == true) {
                (Some("addon"), true) => format!(
                    "install_addon with verified: \"{id}\" and family: the declared model it is made for \
                     (list_addons(family) shows which)"
                ),
                (Some("addon"), false) => format!(
                    "{name} ({id}), an add-on OVS has not verified: find it with find_addons and install it with \
                     install_addon (the user is asked)"
                ),
                (_, true) => format!("install_model({{\"id\": \"{id}\"}})"),
                (_, false) => format!(
                    "{name} ({id}), a model OVS has not verified: find it with find_models and bring it in as \
                     get_guide(\"bring-models-in\") says (the user is asked)"
                ),
            }
        })
        .collect()
}

/// A technique as the agent reads it: the record without its code file name, preview and timestamps, with the
/// versions kept, what is missing here and how to install it, the project's pin and what to do about it. When the
/// project pins an older version, that version's form, models and add-ons are shown: what this project's runs use.
fn technique_entry(t: &Value) -> Value {
    let id = t["id"].as_str().unwrap_or_default();
    if t["deleted"] == true {
        let name = t["name"].as_str().unwrap_or(id);
        let mut out = json!({
            "id": id, "deleted": true, "pin": t["pin"],
            "next": format!(
                "The user deleted {name}, so run_technique can no longer run it in this project (make_again still \
                 works on its results): write a pipeline with run_pipeline and save it with save_technique."
            ),
        });
        if t["name"].is_string() {
            out["name"] = t["name"].clone();
        }
        return out;
    }
    let used = t.get("pinned").filter(|p| p.is_object()).unwrap_or(t);
    let missing = used
        .get("missing")
        .filter(|m| m.is_array())
        .cloned()
        .unwrap_or_else(|| json!([]));
    let mut out = json!({
        "id": id, "name": t["name"], "version": t["version"], "versions": t["versions"],
        "inputs": used["inputs"], "models": used["models"], "addons": used["addons"], "missing": missing,
        "pin": t["pin"], "updateAvailable": t["updateAvailable"], "familyChanged": t["familyChanged"],
    });
    if let Some(d) = used.get("description").filter(|d| d.is_string()) {
        out["description"] = d.clone();
    }
    let mut next = Vec::new();
    if !std::ptr::eq(used, t) {
        next.push(format!(
            "This project uses version {} of {id} (its form, models and add-ons are shown here); version {} is the \
             newest.",
            used["version"], t["version"]
        ));
    }
    let installs = install_hints(&missing);
    if !installs.is_empty() {
        next.push(format!(
            "Not installed here (run_technique refuses until they are): {}.",
            installs.join("; ")
        ));
    }
    if t["updateAvailable"] == true {
        next.push(format!(
            "A newer version of {id} exists: update_technique({{\"technique\": \"{id}\"}}) moves this project to it \
             (new runs only; offer it, do not do it unasked)."
        ));
    }
    if t["familyChanged"] == true {
        next.push(
            "A model's code changed since this project started using it: results may differ; tell the user."
                .to_string(),
        );
    }
    if !next.is_empty() {
        out["next"] = json!(next.join(" "));
    }
    out
}

/// What the agent tells the user about a technique's run (or a Make again of its result): one sentence per thing
/// that made it differ from the technique's own.
fn technique_tell(t: &Value) -> Vec<String> {
    let mut tell = Vec::new();
    let id = t["id"].as_str().unwrap_or_default();
    match t["note"].as_str() {
        Some("pinnedVersionGone") => tell.push(format!(
            "The version of {id} this project used is no longer kept, so the newest (version {}) ran: the result \
             may differ from earlier ones.",
            t["version"]
        )),
        Some("versionGone") => tell.push(format!(
            "The version of {id} that made it is no longer kept, so the code on its recipe card ran."
        )),
        // A note this OVS does not know is a code word, not something to tell the user.
        _ => {}
    }
    if let Some(w) = t["without"].as_array().filter(|w| !w.is_empty()) {
        let ids: Vec<&str> = w.iter().filter_map(Value::as_str).collect();
        tell.push(format!(
            "{id} ran without {} (not installed here), so the result differs from the technique's own.",
            ids.join(", ")
        ));
    }
    if let Some(n) = t["notExact"].as_object().filter(|n| !n.is_empty()) {
        let parts: Vec<String> = n
            .iter()
            .flat_map(|(model, parts)| {
                parts
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(move |(part, v)| {
                        format!("{model} {part} {}", v.as_str().unwrap_or_default())
                    })
            })
            .collect();
        tell.push(format!(
            "The project's pinned model versions were not all installed ({}), so this ran on the best installed \
             ones: the result is not exact.",
            parts.join(", ")
        ));
    }
    if t["familyChanged"] == true {
        tell.push(format!(
            "A model's code changed since this project started using {id}: the result may differ from earlier ones."
        ));
    }
    tell
}

/// What a refused Make again means and what to do next, for the agent (the core's message first).
fn again_refusal(e: &CoreError) -> String {
    let next = match e.code.as_str() {
        "VariantMissing" => {
            "To make it exactly, install that version of the model (a Hugging Face model: install_hf_model({repo, version}) \
             with the version from inspect_model, once the user agreed to the download); or call make_again again with \
             allowNotExact: true to run the best installed version (the result is then marked not exact)."
        }
        "ModelNotInstalled" => {
            "Install the model with install_model (or install_hf_model for a Hugging Face one), then try again."
        }
        "AddonMissing" => "Install the add-on with install_addon, then try again.",
        "InputMissing" => {
            "Use mode \"change\" with inputs that name assets still in the project (list_assets, or import_media), or \
             make a new one with generate."
        }
        // The card's add-ons are re-checked in every mode (inputs are all a Make again can lay over the card).
        "GuideMissing" => {
            "The guide map is gone, so no mode of make_again can run this card: make a new map with make_control_map \
             and call generate with the card's settings (get_recipe) and the new map, or make it with generate \
             without that guide."
        }
        "NoRecipe" if e.message.contains("newer OVS") => {
            if e.message.contains("update OVS") {
                return e.message.clone();
            }
            "Update OVS to make it again."
        }
        "NoRecipe" if e.message.contains("before OVS kept recipe cards") => {
            "Make a new one with generate (its meta.made in list_assets says which model and add-ons it used)."
        }
        "NoRecipe" if e.message.contains("cannot be read") => {
            "The card is damaged: make a new one with generate."
        }
        "NoRecipe" => {
            "Only a picture or video OVS generated can be made again: make a new one with generate."
        }
        "CardInvalid" => {
            "Its recipe card was changed by hand, so it cannot be made again from that card: make a new one with \
             generate, or run the pipeline again with run_pipeline."
        }
        _ if e.status == 404 => "See list_assets for the asset ids.",
        _ => return e.message.clone(),
    };
    format!("{} {next}", e.message)
}

/// The `generate` add-on entry for control map `asset` of `kind` with model `model`, from the core's answer to
/// `/api/controls/guides` (the studio's Guides use the same): its add-on, mode, strength (a pose 1.2, others 0.8),
/// start and end. `Err`: why there is none, and what to install.
fn generate_entry(guides: &Value, kind: &str, asset: &str, model: &str) -> Result<Value, String> {
    match &guides[kind] {
        Value::Object(a) if a.get("kind").and_then(Value::as_str) == Some("controlnet") => {
            let mut e = json!({ "id": a["addon"], "image": asset });
            if let Some(m) = a.get("mode").filter(|m| m.is_string()) {
                e["mode"] = m.clone();
            }
            e["strength"] = json!(if kind == "pose" { 1.2 } else { 0.8 });
            e["start"] = json!(0);
            e["end"] = json!(1);
            Ok(e)
        }
        _ => Err(match guides["install"][kind].as_object() {
            Some(i) => {
                let id = i.get("id").and_then(Value::as_str).unwrap_or_default();
                let family = guides["family"].as_str().unwrap_or(model);
                format!(
                    r#"No installed ControlNet takes {kind} maps for {model}: install the verified add-on {} with install_addon({{"family": "{family}", "verified": "{id}"}}), wait for its job, then ask again."#,
                    i.get("name").and_then(Value::as_str).unwrap_or(id),
                )
            }
            None => format!(
                "No installed ControlNet takes {kind} maps for {model}, and OVS has no verified one for it (a model that takes no ControlNet says so in inspect_model addons): look with find_addons (kind controlnet), or use another kind of guide."
            ),
        }),
    }
}

/// A store card as the agent sees it: what it is, its status here and why in a few words.
fn model_card(m: &Value) -> Value {
    let v = &m["verdict"];
    let r = &v["reasons"];
    let status = v["status"].as_str().unwrap_or("");
    let why = match status {
        "ready" => "installed".to_string(),
        "installable" => match m["download"]["text"].as_str() {
            Some(d) => format!("fits this PC (download: {d})"),
            None => "fits this PC".to_string(),
        },
        "slow" => "runs here, but slowly (the GPU is small for it)".to_string(),
        "tooBig" => format!(
            "needs {} GB of graphics memory; this PC has {} GB",
            r["gpu"]["needGb"], r["gpu"]["haveGb"]
        ),
        "notEnoughDisk" => format!(
            "needs {} GB of disk; {} GB free",
            r["disk"]["needGb"], r["disk"]["freeGb"]
        ),
        "needsAccount" => "the download needs a Hugging Face account and approval".to_string(),
        "unsupportedHere" => "does not run on this PC".to_string(),
        _ => "OVS cannot run this kind of model yet".to_string(),
    };
    // A Hugging Face model is judged at its full size here; its quantized versions may fit (a real agent left two new
    // models as "slow" without looking, 2026-12-14).
    let why = if m["source"] == "huggingface" && matches!(status, "slow" | "tooBig") {
        format!(
            "{why}; judged at full size: inspect_model(repo) finds smaller (quantized) versions that may fit"
        )
    } else {
        why
    };
    let mut out = json!({
        "id": m["id"], "name": m["name"], "summary": m["summary"], "source": m["source"], "repo": m["repo"],
        "kind": m["kind"], "capabilities": m["capabilities"], "status": status, "why": why,
        "sizeGb": m["sizeGb"], "vramGb": m["vramGb"], "license": m["license"], "commercial": m["commercial"],
        "downloads": m["downloads"], "remoteCode": m["remoteCode"],
    });
    // All an install fetches on this PC, the Python packages that are not here among it: the number to tell the user.
    if let Some(d) = m["download"]["text"].as_str() {
        out["download"] = json!(d);
    }
    if let Some(n) = m["likes"].as_u64() {
        out["likes"] = json!(n);
    }
    if let Some(at) = m["createdAt"].as_str() {
        out["createdAt"] = json!(at);
    }
    with_note(&mut out, m);
    with_entry(&mut out, &m["collection"]);
    out
}

/// The version of its weights this PC takes of an entry that comes in several, and all of them to choose from.
pub(crate) fn versions(build: &Value) -> Option<(Value, Value)> {
    let all = build["versions"].as_array().filter(|v| !v.is_empty())?;
    let of = |v: &Value| {
        let mut out =
            json!({"id": v["id"], "vramGb": v["vramGb"], "sizeGb": v["diskGb"], "fits": v["fits"]});
        if v["limits"].is_string() {
            out["limits"] = v["limits"].clone();
        }
        if v["untried"] == true {
            out["tried"] = json!("not yet on this kind of PC");
        } else if v["tried"].is_object() {
            out["tried"] = json!(run_of(&v["tried"]));
        }
        out
    };
    let all: Vec<Value> = all.iter().map(of).collect();
    Some((build["version"].clone(), json!(all)))
}

/// The record of a run in words.
fn run_of(t: &Value) -> String {
    let said = |key: &str| t[key].as_str().unwrap_or_default();
    format!("{} on {}, {}", said("work"), said("card"), said("date"))
}

/// What is known of an entry of the model collection on this kind of PC: whether it ran, its limits, a newer version
/// (the user's to take) or that it was taken back.
fn with_entry(out: &mut Value, entry: &Value) {
    let b = &entry["build"];
    match b["state"].as_str() {
        Some("tried") => out["tried"] = json!(run_of(&b["tried"])),
        Some("not-tried") => {
            out["tried"] = json!(
                "not yet on this kind of PC: tell the user so; install_model asks them in the studio first"
            )
        }
        Some("does-not-run") if b["why"].is_string() => out["why"] = b["why"].clone(),
        _ => {}
    }
    if b["limits"].is_string() {
        out["limits"] = b["limits"].clone();
    }
    if let Some((version, all)) = versions(b) {
        out["version"] = version;
        out["versions"] = all;
    }
    if entry["newer"] == true {
        out["update"] = json!("a newer version is there: the user takes it in the model library");
    }
    if let Some(why) = entry["withdrawn"]["why"].as_str() {
        out["withdrawn"] = json!(why);
    }
}

/// What the collection's list holds that this OVS cannot run.
fn collection_note(list: &Value) -> Option<String> {
    let n = list["leftOut"].as_array().map_or(0, Vec::len);
    if list["needsNewer"] == true {
        return Some(
            "The model collection's new list needs a newer OVS: the user can update it.".into(),
        );
    }
    (n > 0).then(|| {
        format!("{n} more in the model collection need a newer OVS: the user can update it.")
    })
}

/// The core's `note` on a model (an agent-made one that loads its decoder in half precision), when it has one.
fn with_note(out: &mut Value, m: &Value) {
    if let Some(n) = m.get("note").filter(|n| n.is_string()) {
        out["note"] = n.clone();
    }
}

/// What OVS's generator can make today; said when a search finds nothing that runs. Keep in step with the runners
/// (crates/ovs-core/src/models) and the skill's "Making media".
pub const WHAT_OVS_MAKES: &str = concat!(
    "OVS's own models make images, video (without sound), captions from speech, masks, depth and cut-outs. ",
    "Another Hugging Face image or video model can be brought in on this PC: inspect_model, then install_hf_model or ",
    "write_family (get_guide(\"bring-models-in\")). ",
    "For anything else (music, sound effects, voice, other kinds), make a model work on this PC with write_model ",
    "(the user is asked first), or use an audio file or other file the user has (import_media)."
);

/// The likes a new Hugging Face repository needs to be listed by `find_models(sort: "newest")`.
const MIN_NEW_LIKES: u64 = 5;

/// How to choose a model, sent with every `list_models`: an agent reads it at the moment it picks one (a real agent
/// took the first model listed without reading the guide, 2026-12-14). The whole rule: `get_guide("models")`.
const CHOOSING: &str = "OVS has no default model: do not take one because it is listed, installed or verified. \
    For the first picture, video or voice of a kind in a conversation: a style the project uses decides (its needs); \
    else a model the user named or a look's; else one the user chose earlier in this conversation. Otherwise compare \
    what is installed with what is new and in use for that kind (find_models(capability, sort: \"trending\") \
    first, then sort: \"newest\"; judge by createdAt, likes and downloads; inspect_model for two or three), then ask the user in your chat reply which one to use, \
    with your suggestion and why, before anything downloads. get_guide(\"models\"), Choosing a model.";

/// How many models `find_models` answers with at once: an agent reads every one of them.
const FOUND_AT_ONCE: usize = 10;

/// How many of the store's `cards` there are for each capability, and how many of them run on this PC.
fn by_job(cards: &[Value]) -> Value {
    let mut jobs = std::collections::BTreeMap::<&str, (usize, usize)>::new();
    for m in cards {
        let status = m["verdict"]["status"].as_str();
        let runs = matches!(status, Some("ready" | "installable" | "slow"));
        for c in m["capabilities"].as_array().into_iter().flatten() {
            let of = jobs.entry(c.as_str().unwrap_or_default()).or_default();
            of.0 += 1;
            of.1 += usize::from(runs);
        }
    }
    let of = |(job, (all, here))| json!({ "capability": job, "models": all, "runHere": here });
    jobs.into_iter().map(of).collect()
}

/// The note `find_models` adds when none of the models it found can run in OVS (or it found none).
fn find_note(models: &[Value]) -> Option<String> {
    let runs = |m: &Value| matches!(m["status"].as_str(), Some("ready" | "installable" | "slow"));
    (!models.iter().any(runs))
        .then(|| format!("None of these can run in OVS yet. {WHAT_OVS_MAKES}"))
}

pub fn fail(t: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(t)])
}

/// A refusal in the core's words, but a locked track's in ours ([`locked_track_text`]).
pub(crate) fn refusal(e: &CoreError) -> String {
    locked_track_text(e).unwrap_or_else(|| e.message.clone())
}

pub fn error_result(e: &ClientError) -> CallToolResult {
    match e {
        ClientError::Core(c) if locked_track_text(c).is_some() => fail(refusal(c)),
        ClientError::Core(c) if c.code == "StaleVersion" || c.code == "Locked" => fail(STALE_TEXT),
        // The user pressed Stop: the message is all the agent needs.
        ClientError::Core(c) if c.code == "Stopped" => fail(c.message.clone()),
        ClientError::Core(c) if c.code == "NoProject" => {
            fail(format!("{}: {}. {NO_PROJECT_HINT}", c.code, c.message))
        }
        ClientError::Core(c) => fail(format!("{}: {}", c.code, c.message)),
        other => fail(other.to_string()),
    }
}

/// Added to a `NoProject` error: what an agent can do about it.
pub const NO_PROJECT_HINT: &str = concat!(
    "Open one with open_project (list_projects shows recent ones), make one with new_project, ",
    "or ask the user to open one in OVS."
);

/// `Math.round(s * fps)`.
/// Keys `[{atSec, value, ease?}]` as stored keys `{f, v, ease?}`, sorted by frame. `frame_of` turns a frame counted from
/// the item's start into the key's own frame (`None`: out of range). A second key on a frame is refused; the message
/// says "same {same_frame}" and ends with `hint`. Never overflows, whatever `atSec` is.
fn parse_keys(
    list: &[Value],
    fps: f64,
    start: i64,
    same_frame: &str,
    hint: &str,
    frame_of: impl Fn(i64) -> Option<i64>,
) -> Result<Vec<Value>, String> {
    const REACH: i64 = 1 << 40;
    let mut keys: Vec<(i64, f64, Value)> = Vec::new();
    for k in list {
        let (Some(at), Some(v)) = (k["atSec"].as_f64(), k["value"].as_f64()) else {
            return Err("Invalid: every key needs atSec and value (numbers).".into());
        };
        let from_start = frames(at, fps)
            .checked_sub(start)
            .filter(|n| n.abs() <= REACH);
        let Some(f) = from_start.and_then(&frame_of) else {
            return Err(format!(
                "Invalid: a key at {at} s is too far from the clip to be a frame the project can hold."
            ));
        };
        if let Some((_, other, _)) = keys.iter().find(|(g, _, _)| *g == f) {
            return Err(format!(
                "Invalid: keys at {other} s and {at} s are on the same {same_frame}; give each key its own frame (at {fps} fps a frame lasts {:.4} s).{hint}",
                1.0 / fps
            ));
        }
        let mut key = json!({"f": f, "v": v});
        if let Some(e) = k.get("ease").filter(|e| !e.is_null()) {
            key["ease"] = e.clone();
        }
        for side in ["in", "out"] {
            if let Some(h) = k.get(side).filter(|h| !h.is_null()) {
                let (Some(x), Some(v)) = (h["x"].as_f64(), h["value"].as_f64()) else {
                    return Err(format!(
                        "Invalid: {side} is a handle: {{x: 0 to 1, value}} (numbers)."
                    ));
                };
                key[side] = json!({"x": x, "v": v});
            }
        }
        keys.push((f, at, key));
    }
    if keys.is_empty() {
        return Err("Invalid: give at least one key, or a plain number.".into());
    }
    keys.sort_by_key(|(f, _, _)| *f);
    let mut keys: Vec<Value> = keys.into_iter().map(|(_, _, k)| k).collect();
    name_curves(&mut keys);
    Ok(keys)
}

/// Turns the named curves (`smooth`, `snappy`, `overshoot`) of stored keys into the handles they stand for: the file
/// knows only `bezier`. On the last key, which starts nothing, the name goes.
fn name_curves(keys: &mut [Value]) {
    for i in 0..keys.len() {
        let Some(&(_, out, into, rise)) = keys[i]["ease"].as_str().and_then(|e| {
            ovs_project::NAMED_CURVES
                .iter()
                .find(|(name, ..)| *name == e)
        }) else {
            continue;
        };
        if i + 1 == keys.len() {
            keys[i].as_object_mut().map(|k| k.remove("ease"));
            continue;
        }
        let v = |k: &Value| k["v"].as_f64().unwrap_or(0.0);
        let rise = (v(&keys[i + 1]) - v(&keys[i])) * rise;
        keys[i]["ease"] = json!("bezier");
        keys[i]["out"] = json!({"x": out, "v": 0.0});
        keys[i + 1]["in"] = json!({"x": into, "v": if rise == 0.0 { 0.0 } else { rise }});
    }
}

pub(crate) fn frames(s: f64, fps: f64) -> i64 {
    (s * fps + 0.5).floor() as i64
}

/// The ids of a clip's effects list, for refusals.
fn effect_ids(list: &[Value]) -> String {
    let ids: Vec<&str> = list.iter().filter_map(|e| e["id"].as_str()).collect();
    if ids.is_empty() {
        "none".into()
    } else {
        ids.join(", ")
    }
}

/// A page effect's settings `settings` (JSON, as on the clip) checked against its page's `header`
/// (`ovs_project::effect_page::check_settings`): every name one of its settings, of its kind, numbers and keys within
/// range. Err: the tool error's text.
fn check_page(header: &EffectHeader, settings: &Value) -> Result<(), String> {
    let fx = json!({"id": "fx", "effect": "effects/x.html", "on": true, "settings": settings});
    let fx: ovs_project::schema::PageEffect =
        serde_json::from_value(fx).map_err(|e| format!("Invalid: settings: {e}"))?;
    ovs_project::effect_page::check_settings(header, &fx.settings)
        .map_err(|m| format!("Invalid: settings: {m}."))
}

/// `base` (a page effect's settings on the clip) fitted to the page's `header` as it is now, with the plain values
/// `given` on top. The page's header may have changed since the settings were written: a stored setting the header no
/// longer declares, or whose kind changed, is dropped (the page then takes its default), and a stored number or key
/// outside the setting's range is brought inside it. Only what is given is checked: a value replaces that setting (and
/// its keys); `null` clears it, so the page takes its default.
fn page_settings(
    header: &EffectHeader,
    base: Value,
    given: Option<&Map<String, Value>>,
) -> Result<Value, String> {
    let mut base = match base {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    fit_to_header(header, &mut base);
    let mut plain = Map::new();
    for (k, v) in given.into_iter().flatten() {
        match v {
            Value::Null => {
                if !header.settings.iter().any(|s| &s.name == k) {
                    // The same refusal a value for that name gets.
                    check_page(header, &json!({ k.as_str(): 0 }))?;
                }
            }
            Value::Number(_) | Value::String(_) | Value::Bool(_) => {
                plain.insert(k.clone(), v.clone());
            }
            _ => {
                return Err(format!(
                    "Invalid: settings.{k} is a plain value (a number, a colour #rrggbb, true or false, or one of its choices), or null for its default; keys over time go through set_keys with property effects.<id>.{k}."
                ));
            }
        }
    }
    check_page(header, &Value::Object(plain.clone()))?;
    for (k, v) in given.into_iter().flatten() {
        if v.is_null() {
            base.remove(k);
        } else {
            base.insert(k.clone(), v.clone());
        }
    }
    Ok(Value::Object(base))
}

/// Stored page settings `m` fitted to `header`: see [`page_settings`]. A value the header still takes is left as it is
/// (byte for byte).
fn fit_to_header(header: &EffectHeader, m: &mut Map<String, Value>) {
    use ovs_project::effect_page::SettingKind;
    let inside = |x: f64, min: f64, max: f64| {
        if x < min {
            Some(min)
        } else if x > max {
            Some(max)
        } else {
            None
        }
    };
    let js = |x: f64| {
        if x.fract() == 0.0 && x.abs() < 9e15 {
            json!(x as i64)
        } else {
            json!(x)
        }
    };
    m.retain(|name, v| {
        let Some(spec) = header.settings.iter().find(|s| &s.name == name) else {
            return false;
        };
        match &spec.kind {
            SettingKind::Number { min, max, .. } => {
                if let Some(x) = v.as_f64() {
                    if let Some(c) = inside(x, *min, *max) {
                        *v = js(c);
                    }
                    return true;
                }
                let Some(keys) = v.get_mut("keys").and_then(Value::as_array_mut) else {
                    return false;
                };
                if keys.is_empty() || keys.iter().any(|k| k["v"].as_f64().is_none()) {
                    return false;
                }
                for k in keys {
                    if let Some(c) = k["v"].as_f64().and_then(|x| inside(x, *min, *max)) {
                        k["v"] = js(c);
                    }
                }
                true
            }
            SettingKind::Color { .. } => v
                .as_str()
                .is_some_and(ovs_project::effect_page::is_hex_color),
            SettingKind::Toggle { .. } => v.is_boolean(),
            SettingKind::Choice { options, .. } => {
                v.as_str().is_some_and(|s| options.iter().any(|o| o == s))
            }
        }
    });
}

/// How often stop_recording asks whether the recording is saved, and how long it waits.
const RECORDING_POLL: Duration = Duration::from_millis(500);
const RECORDING_SAVE_WAIT: Duration = Duration::from_secs(600);

/// `elapsedSec` beside a recording view's `elapsedMs` (one decimal).
fn add_elapsed_sec(view: &mut Value) {
    if let Some(ms) = view["elapsedMs"].as_f64() {
        view["elapsedSec"] = json!((ms / 100.0).round() / 10.0);
    }
}

/// The long side, in pixels, of the reference pictures `list_styles` shows.
const STYLE_PICTURE_PX: u32 = 512;

/// The refusals of the style routes the agent can act on, each with what to do next (the core's message first).
const STYLE_REFUSALS: [&str; 4] = ["StyleNotFound", "StyleDeleted", "StyleExists", "Exists"];

/// What a refused style call means and what to do next, for the agent (the core's message first).
fn style_refusal(e: &CoreError, tool: &str) -> String {
    let next = match e.code.as_str() {
        "StyleNotFound" => "See list_styles: each style's id and name (either one names it).",
        "StyleDeleted" => {
            "Stop using it: use_style({\"style\": null}), after telling the user and with their yes; or use another \
             style (list_styles)."
        }
        "StyleExists" if tool == "import_style" => {
            "Ask the user which name to give it, then call import_style again with name."
        }
        "StyleExists" => {
            "Give another name (ask the user for one); or, to change that style instead, edit_style saves a new \
             version of it (the old ones stay)."
        }
        "Exists" => "Choose another path, or ask the user whether that file may be removed first.",
        _ => return e.message.clone(),
    };
    format!("{} {next}", e.message)
}

/// The id of style `given` in `listed` (`GET /api/styles`): an id as it is, else a style's name (case and spaces
/// around ignored; names are unique that way), else the name of the deleted style this project still uses. A name no
/// style has goes on as an id (the core then says it is not there).
fn style_id(listed: &Value, given: &str) -> String {
    let styles = listed["styles"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if styles.iter().any(|s| s["id"] == json!(given)) {
        return given.to_string();
    }
    let key = given.trim().to_lowercase();
    let same = |v: &Value| v.as_str().is_some_and(|n| n.trim().to_lowercase() == key);
    if let Some(s) = styles.iter().find(|s| same(&s["name"])) {
        return s["id"].as_str().unwrap_or(given).to_string();
    }
    let pin = &listed["pin"];
    if pin["deleted"] == true && same(&pin["name"]) {
        return pin["id"].as_str().unwrap_or(given).to_string();
    }
    given.to_string()
}

/// What the agent should know about this project's pin (`GET /api/styles`'s `pin`), with the styles listed.
fn pin_next(listed: &Value) -> Option<String> {
    let pin = listed.get("pin").filter(|p| p.is_object())?;
    let (id, name) = (
        pin["id"].as_str().unwrap_or_default(),
        pin["name"].as_str().unwrap_or_default(),
    );
    if pin["deleted"] == true {
        return Some(format!(
            "This project uses the style {name}, which the user deleted: tell the user; use_style({{\"style\": \
             null}}) stops using it (after the user agrees), or use another."
        ));
    }
    let mut next = format!(
        "This project uses the style {name}, version {}: read it with list_styles({{\"style\": \"{id}\"}}) before \
         making anything for it, and follow it.",
        pin["version"]
    );
    if pin["updateAvailable"] == true {
        next.push_str(&format!(
            " A newer version exists: use_style({{\"style\": \"{id}\"}}) moves this project to it (offer it; do \
             not do it unasked)."
        ));
    }
    Some(next)
}

/// What of a style's `have` (`{models: [{name, installed}], looks: [{name, have}], techniques: [{name, have}]}`)
/// this PC lacks, said for the agent, or `None` when it has everything.
fn style_lacks(have: &Value) -> Option<String> {
    let lacking = |k: &str, flag: &str, what: &str| -> Vec<String> {
        have[k]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|n| n[flag] != true)
            .map(|n| format!("{} ({what})", n["name"].as_str().unwrap_or_default()))
            .collect()
    };
    let mut all = lacking("models", "installed", "model");
    all.extend(lacking("looks", "have", "look"));
    all.extend(lacking("techniques", "have", "technique"));
    (!all.is_empty()).then(|| {
        format!(
            "Not on this PC: {}. Tell the user before making a video in this style; a model may be installed \
             (list_models, find_models), or made without it as the document allows.",
            all.join(", ")
        )
    })
}

/// Argument `k` as given, `null` when it is missing (indexing a `Map` with a missing key panics; an optional argument
/// may be missing).
pub(crate) fn arg(a: &Map<String, Value>, k: &str) -> Value {
    a.get(k).cloned().unwrap_or(Value::Null)
}

pub(crate) fn arg_str(a: &Map<String, Value>, k: &str) -> Option<String> {
    a.get(k).and_then(Value::as_str).map(str::to_string)
}

/// Whether an add-on (a `/api/addons` entry) fits a family model's `addons` support: made for one of its base models and
/// of a kind it takes. One the core hides (an adult add-on while Settings does not show them) has no base: never.
fn addon_fits(addon: &Value, support: &Value) -> bool {
    let takes = addon["kind"].as_str().is_some_and(|k| support[k] == true);
    let bases: Vec<&str> = support["base"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    takes
        && addon["base"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|b| bases.iter().any(|c| c.eq_ignore_ascii_case(b)))
}

pub(crate) fn arg_num(a: &Map<String, Value>, k: &str) -> Option<f64> {
    a.get(k).and_then(Value::as_f64)
}

pub(crate) fn transform() -> Value {
    json!({"x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1})
}

/// Tools that only read the project (or write files outside it): they never need control.
pub const READ_TOOLS: [&str; 42] = [
    "find_pauses",
    "measure_loudness",
    "list_luts",
    "read_scopes",
    "list_looks",
    "list_effects",
    "list_techniques",
    "list_styles",
    "get_style_sources",
    "export_style",
    "find_objects",
    "get_control_map",
    "get_scene_example",
    "get_guide",
    "list_projects",
    "write_model",
    "write_family",
    "inspect_model",
    "read_model_docs",
    "get_status",
    "list_models",
    "find_models",
    "install_model",
    "install_hf_model",
    "find_addons",
    "install_addon",
    "list_addons",
    "get_project",
    "get_recovery",
    "get_timeline",
    "get_frame",
    "list_assets",
    "get_pending_edits",
    "get_job",
    "cancel_job",
    "get_recipe",
    "export_otio",
    "export_captions",
    "render",
    "export_queue",
    "list_recording_sources",
    "get_recording",
];

#[derive(Clone)]
struct FpsInfo {
    fps: f64,
    /// The timeline that is open, and all there are.
    open: String,
    timelines: Vec<String>,
    at: Instant,
}

/// Tools that look for their item in every timeline themselves.
const FIND_THEIR_ITEM: [&str; 2] = ["set_steady", "track_object"];

/// Tools a chain step may not be: runs belong to the chain, and chains do not nest.
/// Switching the project mid-chain would leave the chain's run behind in the other project. Pipelines and techniques
/// run agent code: one at a time, each looked at before the next (plan 3c, Decision 8).
pub const NOT_IN_A_CHAIN: [&str; 14] = [
    "cancel_job",
    "export_queue",
    "write_model",
    "write_family",
    "begin_run",
    "end_run",
    "undo_run",
    "run_chain",
    "open_project",
    "new_project",
    "start_recording",
    "stop_recording",
    "run_pipeline",
    "run_technique",
];

/// The tool-call state of one agent (an MCP connection, or a chain): who it is, its open runs, and the version of
/// each item it last saw.
pub struct ToolSession {
    /// `inApp` or `external`: the side whose control an edit claims.
    side: &'static str,
    /// This connection's own name for itself, the same while it lives: the core ends its open runs when it goes away.
    id: String,
    actor: Mutex<Value>,
    /// Open runs, oldest first. Several when subagents of one agent work in parallel (they share this connection):
    /// each edit then names its run (`runId`).
    runs: Mutex<Vec<String>>,
    /// A chain's session: every edit goes to this run, and run tools are refused.
    pinned: Option<String>,
    /// R34 (spec §6): the version of each item this session last saw (get_timeline, an item lookup, or the
    /// `touched` of its own edits). Edits send it as `expect`, so a change the user made after the agent looked is
    /// rejected as stale instead of being overwritten. Other actors' events never update it.
    seen: Mutex<HashMap<String, Value>>,
    /// fps rarely changes: cached briefly so each item edit costs one lookup, not two.
    fps: Mutex<Option<FpsInfo>>,
    /// The timeline each run works on where a call names none: the one that was open when it began, or that it opened
    /// itself since. What a person looks at meanwhile does not move it.
    timelines: Mutex<HashMap<String, String>>,
    /// Models whose notes this session was given (or that had none when it first used them).
    pub(crate) read: Mutex<HashSet<String>>,
    /// The failed jobs of this connection the agent has heard of.
    failed_told: Mutex<HashSet<String>>,
}

/// Schema check of a call's arguments: the tool error for an unknown tool or arguments that do not fit (as in the TS
/// SDK), or `None` when they fit.
pub fn check_args(name: &str, args: &Map<String, Value>) -> Option<CallToolResult> {
    let Some(schema) = schema_of(name) else {
        return Some(fail(format!("MCP error -32602: Tool {name} not found")));
    };
    // generate's add-on entries refuse unknown keys (tools.json says so); everything else is checked as zod did.
    let strict = match name {
        "generate" => crate::schema::strict_items(schema, args, "addons"),
        "save_look" => crate::schema::strict_items(schema, args, "addons")
            .and_then(|()| strict_keys(schema, args, &["style", "from"])),
        "update_look" | "rename_look" | "list_looks" => {
            strict_keys(schema, args, &["style", "from"])
        }
        "save_technique" => crate::schema::strict_items(schema, args, "inputs")
            .and_then(|()| strict_keys(schema, args, &["from"])),
        "run_pipeline" | "list_techniques" | "run_technique" | "update_technique"
        | "rename_technique" => strict_keys(schema, args, &[]),
        "create_style" | "edit_style" | "save_style_as" => {
            crate::schema::strict_items(schema, args, "refs")
                .and_then(|()| strict_keys(schema, args, &["needs"]))
        }
        "list_styles" | "use_style" | "rename_style" | "export_style" | "import_style"
        | "get_style_sources" => strict_keys(schema, args, &[]),
        "write_effect" | "list_effects" | "keep_effect" | "cancel_job" => {
            strict_keys(schema, args, &[])
        }
        "set_track" | "move_track" | "delete_track" | "ripple_delete" | "close_gap"
        | "insert_gap" | "move_items" | "duplicate_items" | "copy_settings" | "replace_clip"
        | "detach_audio" | "set_marker" | "delete_marker" | "export_queue" | "move_to_folder"
        | "edit_folder" | "remove_media" | "relink_media" | "set_transition"
        | "remove_transition" | "set_fade" | "export_captions" | "save_frame" => {
            strict_keys(schema, args, &[])
        }
        "cut_range" => crate::schema::strict_items(schema, args, "ranges")
            .and_then(|()| strict_keys(schema, args, &[])),
        "remove_noise" | "set_master" | "set_sound" | "set_ducking" | "mark_beats"
        | "measure_loudness" | "set_loudness" => strict_keys(schema, args, &[]),
        "set_captions" => crate::schema::strict_items(schema, args, "lines")
            .and_then(|()| strict_keys(schema, args, &[])),
        _ => Ok(()),
    };
    let checked = match (validate(schema, args), strict) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(a), Err(b)) => Err(format!("{a}\n{b}")),
        (Err(e), _) | (_, Err(e)) => Err(e),
    };
    checked.err().map(|msg| {
        fail(format!(
            "MCP error -32602: Input validation error: Invalid arguments for tool {name}: {msg}"
        ))
    })
}

/// The arguments of a call that its tool does not know, and those it does. Most tools go on without them ([`validate`]
/// leaves them alone); the answer then says so, for `in` instead of `inSec` changes what the edit does.
fn left_out(name: &str, args: &Map<String, Value>) -> Option<(Vec<String>, Vec<String>)> {
    let known = schema_of(name)?.get("properties")?.as_object()?;
    let left: Vec<String> = args
        .keys()
        .filter(|k| !known.contains_key(*k))
        .cloned()
        .collect();
    (!left.is_empty()).then(|| (left, known.keys().cloned().collect()))
}

/// `r` with `ignored` and `takes` in its JSON, or beside it where it has none.
fn with_left_out(name: &str, args: &Map<String, Value>, mut r: CallToolResult) -> CallToolResult {
    let Some((left, known)) = left_out(name, args) else {
        return r;
    };
    let said = json!({ "ignored": left, "takes": known });
    for c in &mut r.content {
        let Some(text) = c.as_text() else { continue };
        if let Ok(Value::Object(mut o)) = serde_json::from_str(&text.text) {
            o.extend(said.as_object().cloned().unwrap_or_default());
            *c = ContentBlock::text(compact(&Value::Object(o)));
            return r;
        }
    }
    r.content.push(ContentBlock::text(compact(&said)));
    r
}

/// The look, technique and style tools refuse a key their schema does not name (top level, and inside the objects
/// `nested` names): a dropped `references` or a misspelt `overwrite` or `withoutMissing` would do something else
/// than the agent meant.
fn strict_keys(schema: &Value, args: &Map<String, Value>, nested: &[&str]) -> Result<(), String> {
    let unknown = |o: &Map<String, Value>, known: Option<&Map<String, Value>>, at: &str| {
        let bad: Vec<String> = o
            .keys()
            .filter(|k| known.is_none_or(|p| !p.contains_key(*k)))
            .map(|k| format!("'{k}'"))
            .collect();
        (!bad.is_empty()).then(|| format!("Unrecognized key(s) in object: {}{at}", bad.join(", ")))
    };
    let props = schema.get("properties").and_then(Value::as_object);
    let mut issues: Vec<String> = unknown(args, props, "").into_iter().collect();
    for &k in nested {
        if let Some(o) = args.get(k).and_then(Value::as_object) {
            let known = schema
                .pointer(&format!("/properties/{k}/properties"))
                .and_then(Value::as_object);
            issues.extend(unknown(o, known, &format!(" at {k}")));
        }
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(issues.join("\n"))
    }
}

impl ToolSession {
    pub fn new(side: &'static str) -> ToolSession {
        ToolSession {
            side,
            id: ovs_project::new_id("s"),
            actor: Mutex::new(json!({"kind": "agent", "name": "agent"})),
            runs: Mutex::new(Vec::new()),
            pinned: None,
            seen: Mutex::new(HashMap::new()),
            fps: Mutex::new(None),
            timelines: Mutex::new(HashMap::new()),
            read: Mutex::new(HashSet::new()),
            failed_told: Mutex::new(HashSet::new()),
        }
    }

    /// A chain's session: every edit belongs to `run`.
    pub fn with_run(mut self, run: String) -> ToolSession {
        self.pinned = Some(run);
        self
    }

    /// Run `run` works on `timeline` where a call names none.
    pub fn with_timeline(self, run: &str, timeline: String) -> ToolSession {
        self.works_on(run, &timeline);
        self
    }

    pub(crate) fn works_on(&self, run: &str, timeline: &str) {
        let mut on = self.timelines.lock().unwrap();
        on.insert(run.to_string(), timeline.to_string());
    }

    /// Starts from these last-seen versions (the agent's, when it hands over a chain).
    pub fn with_seen(self, seen: HashMap<String, Value>) -> ToolSession {
        *self.seen.lock().unwrap() = seen;
        self
    }

    pub fn set_actor(&self, actor: Value) {
        *self.actor.lock().unwrap() = actor;
    }

    pub fn actor(&self) -> Value {
        self.actor.lock().unwrap().clone()
    }

    /// Whether this is a chain's own session.
    pub(crate) fn in_a_chain(&self) -> bool {
        self.pinned.is_some()
    }

    pub fn side(&self) -> &'static str {
        self.side
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// Stop ended this session's runs in the core: forget them, so later edits do not name an ended run.
    pub fn forget_runs(&self) {
        self.runs.lock().unwrap().clear();
    }

    pub fn open_runs(&self) -> Vec<String> {
        self.runs.lock().unwrap().clone()
    }

    pub fn seen(&self) -> HashMap<String, Value> {
        self.seen.lock().unwrap().clone()
    }

    pub(crate) async fn project<C: Core>(&self, c: &C) -> Result<Value, ClientError> {
        Ok(c.request("GET", "/api/project", None).await?["project"].take())
    }

    /// The project's frame rate, and the timeline that is open.
    pub(crate) async fn fps_info<C: Core>(&self, c: &C) -> Result<(f64, String), ClientError> {
        let f = self.look(c).await?;
        Ok((f.fps, f.open))
    }

    async fn look<C: Core>(&self, c: &C) -> Result<FpsInfo, ClientError> {
        if let Some(f) = self.fps.lock().unwrap().as_ref()
            && f.at.elapsed() < Duration::from_secs(2)
        {
            return Ok(f.clone());
        }
        let r = c.request("GET", "/api/project", None).await?;
        let p = &r["project"];
        let ids = p["sequenceIds"].as_array().into_iter().flatten();
        let f = FpsInfo {
            fps: p["fps"].as_f64().unwrap_or(30.0),
            open: (r["openSequence"].as_str())
                .or_else(|| p["mainSequence"].as_str())
                .unwrap_or_default()
                .to_string(),
            timelines: ids.filter_map(|i| i.as_str().map(str::to_string)).collect(),
            at: Instant::now(),
        };
        *self.fps.lock().unwrap() = Some(f.clone());
        Ok(f)
    }

    /// The list of timelines, or which one is open, has changed.
    pub(crate) fn forget_timelines(&self) {
        *self.fps.lock().unwrap() = None;
    }

    /// The run whose timeline a call works on: the one it names, else the chain's, else the one begun last.
    pub(crate) fn run_named(&self, a: &Map<String, Value>) -> Option<String> {
        arg_str(a, "runId")
            .filter(|r| !r.is_empty())
            .or_else(|| self.pinned.clone())
            .or_else(|| self.runs.lock().unwrap().last().cloned())
    }

    /// The timeline a call works on that names none: its run's, else the open one.
    pub(crate) async fn work_timeline<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<String, ClientError> {
        let f = self.look(c).await?;
        let Some(run) = self.run_named(a) else {
            return Ok(f.open);
        };
        let mut on = self.timelines.lock().unwrap();
        if let Some(t) = on.get(&run).filter(|t| f.timelines.contains(t)) {
            return Ok(t.clone());
        }
        on.insert(run, f.open.clone());
        Ok(f.open)
    }

    /// `a` with the timeline it is about as its `sequence`, for a tool that takes one and a call that names none: the
    /// one its item lies in, else [`Self::work_timeline`]. With one timeline in the project there is nothing to say.
    async fn with_sequence<C: Core>(
        &self,
        c: &C,
        name: &str,
        mut a: Map<String, Value>,
    ) -> Result<Map<String, Value>, ClientError> {
        let takes = schema_of(name).is_some_and(|s| s["properties"]["sequence"].is_object());
        let named = arg_str(&a, "sequence").is_some_and(|s| !s.is_empty());
        // The caption track named says where it is.
        let by_track = name == "generate" && arg_str(&a, "wordsOf").is_some();
        if !takes || named || by_track || FIND_THEIR_ITEM.contains(&name) {
            return Ok(a);
        }
        if self.look(c).await?.timelines.len() < 2 {
            return Ok(a);
        }
        let item = (["item", "from", "picked"].iter())
            .find_map(|k| arg_str(&a, k))
            .or_else(|| {
                let several = a.get("items").or_else(|| a.get("clips"))?;
                several.get(0)?.as_str().map(str::to_string)
            });
        let of_item = match item {
            Some(id) => {
                let path = format!("/api/item/{}", enc(&id));
                let r = c.request("GET", &path, None).await.ok();
                r.and_then(|r| r["sequence"].as_str().map(str::to_string))
            }
            None => None,
        };
        let seq = match of_item {
            Some(s) => s,
            None => self.work_timeline(c, &a).await?,
        };
        a.insert("sequence".into(), Value::String(seq));
        Ok(a)
    }

    /// Drops what this session remembered about the open project (after it switched to another).
    fn forget_project(&self) {
        self.forget_timelines();
        self.timelines.lock().unwrap().clear();
        self.seen.lock().unwrap().clear();
        // Its open runs stay with it: an edit of the new project cannot be in one.
        self.forget_runs();
    }

    /// A model was written: this session knows the notes it gave, or hears that it gave none.
    async fn wrote_model<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
        r: CallToolResult,
    ) -> CallToolResult {
        let answer = r.content.first().and_then(|c| c.as_text());
        let Some(mut answer) = answer
            .filter(|_| r.is_error != Some(true))
            .and_then(|t| serde_json::from_str::<Value>(&t.text).ok())
        else {
            return r;
        };
        let recipe = arg(a, "recipe");
        let id = recipe["id"].as_str().unwrap_or_default();
        if a.get("notes").is_some_and(|n| !n.is_null()) {
            self.note_read(id);
            let repo = recipe["files"][0]["repo"].as_str().unwrap_or_default();
            if let Some(left) = crate::models::unread_docs(c, repo).await {
                answer["notes"] = json!(format!(
                    "Saved, but nobody read all its makers wrote. Not read: {left}. Read that with read_model_docs while this \
                     installs, and add what the notes lack with set_model_guide."
                ));
            }
        } else {
            answer["notes"] = json!(format!(
                "None came with it. Unless {id} has some already, save what its makers' documents say (you have just read \
                 them) with set_model_guide."
            ));
        }
        json_result(&answer)
    }

    /// These versions are the last ones this session saw.
    pub(crate) fn note_versions(&self, versions: impl Iterator<Item = (String, Value)>) {
        self.seen.lock().unwrap().extend(versions);
    }

    /// The next edit of these items looks them up afresh.
    pub(crate) fn forget_items(&self, ids: &[String]) {
        let mut seen = self.seen.lock().unwrap();
        for id in ids {
            seen.remove(id);
        }
    }

    /// The version of the item this session saw last; `None` when it never did.
    pub(crate) fn seen_version(&self, item: &str) -> Option<Value> {
        self.seen.lock().unwrap().get(item).cloned()
    }

    fn note_items(&self, seq: &Value) {
        let mut seen = self.seen.lock().unwrap();
        for t in seq["tracks"].as_array().into_iter().flatten() {
            for it in t["items"].as_array().into_iter().flatten() {
                if let (Some(id), v) = (it["id"].as_str(), &it["version"])
                    && v.is_number()
                {
                    seen.insert(id.to_string(), v.clone());
                }
            }
        }
    }

    /// The version to send as `expect`: the last one this connection saw; read fresh only for never-seen items.
    pub(crate) async fn expected_version<C: Core>(
        &self,
        c: &C,
        seq: &str,
        item: &str,
    ) -> Result<Value, ClientError> {
        if let Some(v) = self.seen.lock().unwrap().get(item) {
            return Ok(v.clone());
        }
        let r = c
            .request(
                "GET",
                &format!("/api/item/{}?sequence={}", enc(item), enc(seq)),
                None,
            )
            .await?;
        let v = r["item"]["version"].clone();
        self.seen
            .lock()
            .unwrap()
            .insert(item.to_string(), v.clone());
        Ok(v)
    }

    /// The run a call belongs to: the open run its `runId` names, else the only open run, else none. A tool error when
    /// the id is not an open run, or several are open and the call did not say which.
    pub(crate) fn pick_run(&self, a: &Map<String, Value>) -> Result<Option<String>, String> {
        if let Some(run) = &self.pinned {
            return Ok(Some(run.clone()));
        }
        let open = self.runs.lock().unwrap().clone();
        match arg_str(a, "runId").filter(|r| !r.is_empty()) {
            Some(id) if open.contains(&id) => Ok(Some(id)),
            Some(id) if open.is_empty() => Err(format!(
                "Invalid: run {id} is not open. Call begin_run first."
            )),
            Some(id) => Err(format!(
                "Invalid: run {id} is not open. Open runs: {}.",
                open.join(", ")
            )),
            None => match open.as_slice() {
                [] => Ok(None),
                [one] => Ok(Some(one.clone())),
                _ => Err(format!(
                    "Invalid: several runs are open ({}); pass runId to say which one this belongs to.",
                    open.join(", ")
                )),
            },
        }
    }

    pub(crate) async fn apply<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
        ops: Vec<Value>,
    ) -> Result<CallToolResult, ClientError> {
        self.apply_with(c, a, ops, Map::new()).await
    }

    /// [`Self::apply`], with `extra` fields added to the answer after the usual `{touched, rev, entryId, created}`.
    pub(crate) async fn apply_with<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
        ops: Vec<Value>,
        extra: Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let r = match self.post_ops(c, a, ops).await? {
            Ok(r) => r,
            Err(e) => return Ok(e),
        };
        let mut out = changed(&r);
        for (k, v) in extra {
            out[k.as_str()] = v;
        }
        Ok(json_result(&out))
    }

    /// Sends an edit and keeps the versions it gave the items: the core's answer, or a tool error about the run.
    pub(crate) async fn post_ops<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
        ops: Vec<Value>,
    ) -> Result<Result<Value, CallToolResult>, ClientError> {
        let run = match self.pick_run(a) {
            Ok(r) => r,
            Err(e) => return Ok(Err(fail(e))),
        };
        let mut body = Map::new();
        body.insert("actor".into(), self.actor());
        if let Some(r) = run {
            body.insert("runId".into(), Value::String(r));
        }
        body.insert("ops".into(), Value::Array(ops.clone()));
        let r = match c
            .request("POST", "/api/ops", Some(&Value::Object(body)))
            .await
        {
            Ok(r) => r,
            Err(e) => {
                // R34 (parked loop fix): a stale reply means our version of that item is wrong. Forget it, so the
                // next edit looks the item up afresh even if the agent's re-read was a range that missed it.
                if let ClientError::Core(ce) = &e
                    && ce.code == "StaleVersion"
                {
                    let mut seen = self.seen.lock().unwrap();
                    match &ce.item {
                        Some(item) => {
                            seen.remove(item);
                        }
                        None => {
                            for op in &ops {
                                if let Some(i) = op["item"].as_str() {
                                    seen.remove(i);
                                }
                            }
                        }
                    }
                }
                return Err(e);
            }
        };
        {
            let mut seen = self.seen.lock().unwrap();
            if let Some(t) = r["touched"].as_object() {
                for (id, v) in t {
                    if v.is_number() {
                        seen.insert(id.clone(), v.clone());
                    }
                }
            }
            for op in &ops {
                if op["op"] == "deleteItem"
                    && let Some(i) = op["item"].as_str()
                {
                    seen.remove(i);
                }
            }
        }
        Ok(Ok(r))
    }

    /// Runs one tool call: unknown names and arguments that do not fit the schema are tool errors, as in the TS SDK.
    /// Runs one tool call: unknown names and arguments that do not fit the schema are tool errors, as in the TS SDK.
    pub async fn call<C: Core>(
        &self,
        c: &C,
        name: &str,
        args: Map<String, Value>,
    ) -> CallToolResult {
        if let Some(r) = check_args(name, &args) {
            return r;
        }
        if self.pinned.is_some() && NOT_IN_A_CHAIN.contains(&name) {
            return fail(format!("Invalid: {name} cannot be a step of a chain."));
        }
        let side = self.side;
        // Ask only when this side is not known to be in control (a `control` event clears that at once). A chain asked
        // when it was handed over: its steps go on whoever begins meanwhile, each kept safe by versions and its run.
        if !READ_TOOLS.contains(&name)
            && self.pinned.is_none()
            && c.control_owner().as_deref() != Some(side)
        {
            let client = self.actor()["name"].as_str().unwrap_or("agent").to_string();
            let body = json!({ "side": side, "client": client });
            match c.request("POST", "/api/control/claim", Some(&body)).await {
                Ok(_) => c.set_control_owner(Some(side.to_string())),
                // The other side is editing: say so, with what the user can do.
                Err(ClientError::Core(e)) if e.code == "NotInControl" => return fail(e.message),
                // A core without control (older version) lets every edit through, as before.
                Err(_) => {}
            }
        }
        let r = match self.with_sequence(c, name, args).await {
            Ok(args) => {
                let r = self.run(name, &args, c).await;
                with_left_out(name, &args, r.unwrap_or_else(|e| error_result(&e)))
            }
            Err(e) => error_result(&e),
        };
        self.with_failures(c, r).await
    }

    /// `r`, and under it each job this connection started that failed since: an agent that went on with something else
    /// hears of it with its next call, once.
    async fn with_failures<C: Core>(&self, c: &C, mut r: CallToolResult) -> CallToolResult {
        let new: Vec<String> = {
            let mut told = self.failed_told.lock().unwrap();
            let ids = c.failed_jobs().into_iter();
            ids.filter(|id| told.insert(id.clone())).collect()
        };
        if new.is_empty() {
            return r;
        }
        // The answer itself may be about it (get_job, get_status).
        let said: Vec<String> = (r.content.iter())
            .filter_map(|c| c.as_text().map(|t| t.text.clone()))
            .filter(|t| t.contains("\"failed\""))
            .collect();
        let new = new
            .iter()
            .filter(|id| !said.iter().any(|t| t.contains(*id)));
        for id in new {
            let Ok(j) = c
                .request("GET", &format!("/api/jobs/{}", enc(id)), None)
                .await
            else {
                continue;
            };
            let why = j["error"].as_str().unwrap_or("no reason was given");
            r.content.push(ContentBlock::text(format!(
                "A job you started has failed: {} ({id}): {}. get_job says more.",
                j["label"].as_str().unwrap_or("a job"),
                crate::answers::one_line(why).trim_end_matches('.')
            )));
        }
        r
    }

    /// The item as the core has it, for the tools that need its timing: `(item, version to expect)`. The version is the
    /// last one this connection saw, as in [`Self::expected_version`].
    pub(crate) async fn item_for_keys<C: Core>(
        &self,
        c: &C,
        seq: &str,
        id: &str,
    ) -> Result<Result<(ovs_project::Item, Value), CallToolResult>, ClientError> {
        let r = c
            .request(
                "GET",
                &format!("/api/item/{}?sequence={}", enc(id), enc(seq)),
                None,
            )
            .await?;
        let version = self
            .seen
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .unwrap_or_else(|| r["item"]["version"].clone());
        match ovs_project::schema::parse_json::<ovs_project::Item>(r["item"].clone()) {
            Ok(item) => Ok(Ok((item, version))),
            Err(e) => Ok(Err(fail(format!(
                "Invalid: item {id} could not be read: {e}"
            )))),
        }
    }

    /// `set_chroma_key`: a clip's key, only what the call names changed; what a new one lacks is what the app gives it.
    async fn set_chroma_key<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let (_, main) = self.fps_info(c).await?;
        let seq = arg_str(a, "sequence").unwrap_or(main);
        let id = arg_str(a, "item").unwrap_or_default();
        let (item, version) = match self.item_for_keys(c, &seq, &id).await? {
            Ok(x) => x,
            Err(e) => return Ok(e),
        };
        let ovs_project::Item::Clip(clip) = &item else {
            return Ok(fail(format!(
                "Invalid: {id} is not a clip; a chroma key is for clips of video or images."
            )));
        };
        let chroma = if a.get("remove") == Some(&Value::Bool(true)) {
            Value::Null
        } else {
            // packages/project/src/chroma.ts CHROMA_DEFAULTS.
            let mut v = match &clip.chroma {
                Some(k) => json!(k),
                None if a.contains_key("color") => {
                    json!({"range": 0.4, "edge": 0.2, "spill": 0.5})
                }
                None => {
                    return Ok(fail(format!(
                        "Invalid: {id} has no chroma key yet: give color, the colour to take out (look at it with get_frame)."
                    )));
                }
            };
            for k in ["color", "range", "edge", "spill"] {
                if let Some(x) = a.get(k) {
                    v[k] = x.clone();
                }
            }
            v
        };
        let op = json!({"op": "setItem", "sequence": seq, "item": id, "patch": {"chroma": chroma}, "expect": version});
        self.apply(c, a, vec![op]).await
    }

    /// `set_shape_masks`: all the drawn masks of a clip, scene or adjustment clip. Keys come in timeline seconds and are
    /// kept in the item's own frames, as `set_keys` does it.
    async fn set_shape_masks<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let (fps, main) = self.fps_info(c).await?;
        let seq = arg_str(a, "sequence").unwrap_or(main);
        let id = arg_str(a, "item").unwrap_or_default();
        let (item, version) = match self.item_for_keys(c, &seq, &id).await? {
            Ok(x) => x,
            Err(e) => return Ok(e),
        };
        let tm = match &item {
            ovs_project::Item::Clip(clip) => clip.speed_map().and_then(|m| m.try_prepare().ok()),
            ovs_project::Item::Scene(_) | ovs_project::Item::Adjustment(_) => None,
            _ => {
                return Ok(fail(format!(
                    "Invalid: {id} is not a clip, a scene or an adjustment clip; only those have drawn masks."
                )));
            }
        };
        let key_of = |cut: i64| match &tm {
            Some(t) => t.key_frame_at(cut as f64),
            None => ovs_project::item_key_frame(&item, cut),
        };
        let mut shapes = vec![];
        for (n, s) in a
            .get("shapes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
        {
            let mut s = s.as_object().cloned().unwrap_or_default();
            s.entry("id")
                .or_insert_with(|| json!(format!("m{}", n + 1)));
            if s.get("invert") == Some(&Value::Bool(false)) {
                s.remove("invert");
            }
            for k in ["x", "y", "w", "h", "rotation", "feather"] {
                if let Some(Value::Array(list)) = s.get(k) {
                    match parse_keys(list, fps, item.start(), "picture frame", "", |cut| {
                        Some(key_of(cut))
                    }) {
                        Ok(keys) => s.insert(k.into(), json!({ "keys": keys })),
                        Err(e) => return Ok(fail(format!("shape {}, {k}: {e}", n + 1))),
                    };
                }
            }
            shapes.push(Value::Object(s));
        }
        let shapes = if shapes.is_empty() {
            Value::Null
        } else {
            Value::Array(shapes)
        };
        let op = json!({"op": "setItem", "sequence": seq, "item": id, "patch": {"shapes": shapes}, "expect": version});
        self.apply(c, a, vec![op]).await
    }

    /// `set_keys`: one property of a clip or scene over time. Timeline seconds become the item's own key frames
    /// (`ovs_project::item_key_frame`, the one mapping), so keys follow the picture through trims and splits.
    async fn set_keys<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let (fps, main) = self.fps_info(c).await?;
        let seq = arg_str(a, "sequence").unwrap_or(main);
        let id = arg_str(a, "item").unwrap_or_default();
        let property = arg_str(a, "property").unwrap_or_default();
        let (item, version) = match self.item_for_keys(c, &seq, &id).await? {
            Ok(x) => x,
            Err(e) => return Ok(e),
        };
        // The schema names the keyable properties (its `anyOf` is not checked before the call); this keeps the patch
        // below from ever writing a field such as `in` or `out` (a trim).
        let page_key = effect_property(&property);
        if page_key.is_none() && !KEYABLE.contains(&property.as_str()) {
            return Ok(fail(format!(
                "Invalid: {property} cannot change over time. set_keys takes {}, or effects.<id>.<setting> for a number setting of an effect page on a clip.",
                KEYABLE.join(", ")
            )));
        }
        let is_clip = matches!(item, ovs_project::Item::Clip(_));
        // An adjustment clip has the colour's keys only.
        let adjusts = matches!(item, ovs_project::Item::Adjustment(_));
        if adjusts && !property.starts_with("color.") {
            return Ok(fail(format!(
                "Invalid: {property} is not on an adjustment clip; {id} has color.* only (its looks take no keys)."
            )));
        }
        if !is_clip && !adjusts && !matches!(item, ovs_project::Item::Scene(_)) {
            return Ok(fail(format!(
                "Invalid: {id} is not a clip, a scene or an adjustment clip; only those have keys."
            )));
        }
        if !is_clip && page_key.is_some() {
            return Ok(fail(format!(
                "Invalid: {id} is a scene; effects and their keys are on clips."
            )));
        }
        // Speed is the clip's own timing, so it goes through the same code as set_speed.
        if property == "speed" {
            return self
                .speed_edit(
                    c,
                    a,
                    &seq,
                    &id,
                    &item,
                    version,
                    ("keys", a.get("keys").unwrap_or(&Value::Null)),
                )
                .await;
        }
        // One time map for the whole call: `item_key_frame` would build it again for every key.
        let tm = match &item {
            ovs_project::Item::Clip(clip) => clip.speed_map().and_then(|m| m.try_prepare().ok()),
            _ => None,
        };
        let key_of = |cut: i64| match &tm {
            Some(t) => t.key_frame_at(cut as f64),
            None => ovs_project::item_key_frame(&item, cut),
        };
        let slow = match &item {
            ovs_project::Item::Clip(clip) => match &clip.speed {
                Some(ovs_project::Keyed::Num(v)) => v.abs() < 1.0,
                Some(ovs_project::Keyed::Keys { keys }) => keys.iter().any(|k| k.v.abs() < 1.0),
                None => false,
            },
            _ => false,
        };
        let (group, field) = match property.split_once('.') {
            Some((g, f)) => (g.to_string(), f.to_string()),
            None => (String::new(), property.clone()),
        };
        if !is_clip && !adjusts && (group == "color" || property == "volumeDb") {
            return Ok(fail(format!(
                "Invalid: {property} is for clips; {id} is a scene (a scene has transform keys only)."
            )));
        }
        let value = match a.get("keys") {
            Some(n) if n.is_number() => n.clone(),
            Some(Value::Array(list)) => {
                let hint = if slow {
                    " This clip plays slower than its footage, so one frame of the footage lasts several timeline frames and keys closer together than that land on the same footage frame."
                } else {
                    ""
                };
                match parse_keys(list, fps, item.start(), "picture frame", hint, |cut| {
                    Some(key_of(cut))
                }) {
                    Ok(keys) => json!({ "keys": keys }),
                    Err(e) => return Ok(fail(e)),
                }
            }
            _ => {
                return Ok(fail(
                    "Invalid: keys is a number or a list of {atSec, value, ease?}.",
                ));
            }
        };
        if let Some(setting) = page_key {
            return self
                .page_effect_keys(c, a, (&seq, &id), (&item, version), setting, value)
                .await;
        }
        let patch = match group.as_str() {
            "transform" | "color" => json!({ group.as_str(): { field.as_str(): value } }),
            _ => json!({ field.as_str(): value }),
        };
        let op = json!({"op": "setItem", "sequence": seq, "item": id, "patch": patch, "expect": version});
        self.apply(c, a, vec![op]).await
    }

    /// `set_speed`: a clip's speed as a ratio (`0.5`, `-1` plays backwards) or keys over timeline seconds.
    async fn set_speed<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let (_, main) = self.fps_info(c).await?;
        let seq = arg_str(a, "sequence").unwrap_or(main);
        let id = arg_str(a, "item").unwrap_or_default();
        let (item, version) = match self.item_for_keys(c, &seq, &id).await? {
            Ok(x) => x,
            Err(e) => return Ok(e),
        };
        let smooth = a.get("smooth").and_then(Value::as_bool);
        let speed = a.get("speed");
        if smooth.is_some() && speed.is_none() {
            return self.smooth(c, a, &seq, &id, smooth == Some(true)).await;
        }
        let given = speed.unwrap_or(&Value::Null);
        let done = self
            .speed_edit(c, a, &seq, &id, &item, version, ("speed", given))
            .await?;
        let (Some(on), None | Some(false)) = (smooth, done.is_error) else {
            return Ok(done);
        };
        // The speed is set: what becomes of the smooth part is told beside it, a refusal too.
        let read = |r: &CallToolResult| -> String {
            let texts = r.content.iter().filter_map(|c| c.as_text());
            texts.map(|t| t.text.as_str()).collect()
        };
        let Ok(mut out) = serde_json::from_str::<Value>(&read(&done)) else {
            return Ok(done);
        };
        match self.smooth(c, a, &seq, &id, on).await {
            Ok(r) if r.is_error == Some(true) => out["smoothError"] = json!(read(&r)),
            Ok(r) => out["smooth"] = serde_json::from_str(&read(&r)).unwrap_or(Value::Null),
            Err(e) => out["smoothError"] = json!(read(&error_result(&e))),
        }
        Ok(json_result(&out))
    }

    /// Smooth of `set_speed`: a job that makes the frames in between, or `{applied}` when there is nothing to make.
    async fn smooth<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
        seq: &str,
        id: &str,
        on: bool,
    ) -> Result<CallToolResult, ClientError> {
        let mut body = json!({ "sequence": seq, "items": [id], "on": on, "actor": self.actor() });
        match self.pick_run(a) {
            Ok(Some(r)) => body["runId"] = json!(r),
            Ok(None) => {}
            Err(m) => return Ok(fail(m)),
        }
        match c.request("POST", "/api/smooth", Some(&body)).await {
            Ok(v) => Ok(json_result(&short_job(v))),
            Err(ClientError::Core(e)) if matches!(e.status, 400 | 404 | 409) => {
                Ok(fail(refusal(&e)))
            }
            Err(e) => Err(e),
        }
    }

    /// The one speed edit behind `set_speed` and `set_keys speed`. `given` is a number or `[{atSec, value, ease?}]`
    /// (`param` names the argument it came from, for messages). The clip's new length, its source range and the start
    /// of its map come from `ClipItem::try_with_speed`; the room before the next item on its track from `room_after`
    /// (no ripple: a longer clip stops at the next one). Speed keys are in speed frames: `speedCut + frame - start`.
    /// The core copies the timing onto linked copies, and ends a clip taken back to plain speed at the next item.
    #[allow(clippy::too_many_arguments)]
    async fn speed_edit<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
        seq: &str,
        id: &str,
        item: &ovs_project::Item,
        version: Value,
        (param, given): (&str, &Value),
    ) -> Result<CallToolResult, ClientError> {
        use ovs_project::Keyed;
        let (fps, _) = self.fps_info(c).await?;
        let ovs_project::Item::Clip(clip) = item else {
            return Ok(fail(format!(
                "Invalid: {id} is not a clip. Only clips of video or audio have a speed; scenes, captions, blurs and sequence items do not."
            )));
        };
        let project = self.project(c).await?;
        if project["assets"][clip.asset.as_str()]["kind"] == "image" {
            return Ok(fail(format!(
                "Invalid: {id} shows a still image, which looks the same at any speed. Speed is for video and audio clips."
            )));
        }
        let speed = match given {
            Value::Number(n) => Keyed::Num(n.as_f64().unwrap_or(f64::NAN)),
            Value::Array(list) => {
                let cut = clip.speed_cut.unwrap_or(0);
                let keys = match parse_keys(list, fps, clip.start, "frame", "", |from_start| {
                    cut.checked_add(from_start)
                }) {
                    Ok(k) => k,
                    Err(e) => return Ok(fail(e)),
                };
                match serde_json::from_value::<Keyed>(json!({ "keys": keys })) {
                    Ok(k) => k,
                    Err(e) => return Ok(fail(format!("Invalid: speed keys: {e}"))),
                }
            }
            _ => {
                return Ok(fail(format!(
                    "Invalid: {param} is a number (0.5 is half speed, 2 is double, -1 plays backwards) or a list of {{atSec, value, ease?}} for a speed ramp."
                )));
            }
        };
        let sq = c
            .request("GET", &format!("/api/sequence/{}", enc(seq)), None)
            .await?;
        let sequence: ovs_project::Sequence = match serde_json::from_value(sq) {
            Ok(s) => s,
            Err(e) => {
                return Ok(fail(format!(
                    "Invalid: sequence {seq} could not be read: {e}"
                )));
            }
        };
        let room = ovs_project::room_after(&sequence, id);
        let new = match clip.try_with_speed(speed.clone(), room) {
            Ok(n) => n,
            Err(e) => return Ok(fail(format!("Invalid: {e}."))),
        };
        let length_sec = (new.len() as f64 / fps * 10000.0).round() / 10000.0;
        // Plain speed asked of a clip that has none and already fits: nothing to change (no undo entry).
        if new.speed.is_none() && clip.speed.is_none() && new.out == clip.out {
            return Ok(json_result(
                &json!({"unchanged": true, "lengthSec": length_sec}),
            ));
        }
        // Without the room it would have been longer: the clip ran into the next one and ends there.
        let shortened = match clip.try_with_speed(speed, None) {
            Ok(n) => room.is_some_and(|r| n.len() > r),
            Err(_) => false,
        };
        let patch = if new.speed.is_some() {
            json!({"speed": new.speed, "speedFrom": new.speed_from, "speedCut": new.speed_cut, "duration": new.duration})
        } else {
            json!({"speed": null})
        };
        // Back to plain speed keeps the range the clip showed, ended by the engine at the next item when that is closer
        // (its linked copies follow by the mirror): one op.
        let ops = vec![
            json!({"op": "setItem", "sequence": seq, "item": id, "patch": patch, "expect": version}),
        ];
        let mut extra = Map::new();
        extra.insert("lengthSec".into(), json!(length_sec));
        if shortened {
            extra.insert("shortened".into(), json!(true));
        }
        self.apply_with(c, a, ops, extra).await
    }

    /// `add_effect`, `set_effect` and `remove_effect`: a clip's effects list. A built-in look's channels come from the
    /// one generator in `ovs_project::presets`; an effect page's settings are checked against its header
    /// (`ovs_project::effect_page::check_settings`), and a built-in or kept page is copied into the project first
    /// (`POST /api/effects/use`). Effects go on clips of video and images only.
    async fn effect_tool<C: Core>(
        &self,
        name: &str,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        use ovs_project::schema::{PresetKind, PresetSettings};
        let (fps, main) = self.fps_info(c).await?;
        let seq = arg_str(a, "sequence").unwrap_or(main);
        let id = arg_str(a, "item").unwrap_or_default();
        let (item, version) = match self.item_for_keys(c, &seq, &id).await? {
            Ok(x) => x,
            Err(e) => return Ok(e),
        };
        let effects = match &item {
            ovs_project::Item::Clip(clip) => {
                if name != "remove_effect"
                    && let Some(refusal) = self.sound_only(c, &seq, &id, clip).await?
                {
                    return Ok(refusal);
                }
                serde_json::to_value(&clip.effects)
            }
            ovs_project::Item::Adjustment(adj) => {
                let what = arg_str(a, "effect").unwrap_or_default();
                if name == "add_effect"
                    && serde_json::from_value::<PresetKind>(json!(what)).is_err()
                {
                    return Ok(fail(format!(
                        "Invalid: {id} is an adjustment clip; it takes the built-in looks (shake, zoomPunch, pushIn, flash), not an effect page. Put a page on the clips themselves."
                    )));
                }
                serde_json::to_value(&adj.effects)
            }
            _ => {
                return Ok(fail(format!(
                    "Invalid: {id} is not a clip. Effects go on clips of video or images, not on scenes, captions, blurs or sequences."
                )));
            }
        };
        let mut list: Vec<Value> = effects
            .ok()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let given = a.get("settings").and_then(Value::as_object);
        let at_of = |sec: f64| ovs_project::item_key_frame(&item, frames(sec, fps) - item.start());
        // A built-in look's settings: the given ones on top of `base`; seconds become key frames.
        let overlay = |base: &mut Value| -> Result<(), String> {
            let Some(g) = given else { return Ok(()) };
            if let Some(k) = g.keys().find(|k| !PRESET_SETTINGS.contains(&k.as_str())) {
                return Err(format!(
                    "Invalid: {k} is not a setting of the built-in looks; they take {}.",
                    PRESET_SETTINGS.join(", ")
                ));
            }
            // The schema leaves their kinds open (an effect page's setting may share a name): checked here.
            for (k, v) in g.iter().filter(|(_, v)| !v.is_null()) {
                let n = v.as_f64();
                let why = match k.as_str() {
                    "atSec" if !n.is_some_and(|n| n >= 0.0) => {
                        "atSec is a number of seconds from 0 (where the look starts on the timeline)"
                    }
                    "lengthSec" if !n.is_some_and(|n| n > 0.0) => {
                        "lengthSec is a number of seconds above 0"
                    }
                    "strength" if n.is_none() => "strength is a number",
                    "speed" if n.is_none() => "speed is a number",
                    "seed" if n.is_none_or(|n| n.fract() != 0.0) => "seed is a whole number",
                    "color" if !v.is_string() => "color is a colour #rrggbb",
                    _ => continue,
                };
                return Err(format!("Invalid: {why}."));
            }
            if let Some(s) = g.get("atSec").and_then(Value::as_f64) {
                base["at"] = json!(at_of(s));
            }
            if let Some(s) = g.get("lengthSec").and_then(Value::as_f64) {
                base["length"] = json!(frames(s, fps).max(1));
            }
            for k in ["strength", "speed", "seed", "color"] {
                if let Some(v) = g.get(k).filter(|v| !v.is_null()) {
                    base[k] = v.clone();
                }
            }
            Ok(())
        };
        let preset_of =
            |base: &mut Value, kind: PresetKind| -> Result<(PresetSettings, Value), String> {
                overlay(base)?;
                let s: PresetSettings = serde_json::from_value(base.clone())
                    .map_err(|e| format!("Invalid: settings: {e}"))?;
                let ch = ovs_project::presets::preset_channels(kind, &s, fps).map_err(|e| {
                    if e.starts_with("Invalid") {
                        e
                    } else {
                        format!("Invalid: {e}")
                    }
                })?;
                let ch = serde_json::to_value(ch).map_err(|e| e.to_string())?;
                Ok((s, ch))
            };
        let extra = match name {
            "add_effect" => {
                let what = arg_str(a, "effect").unwrap_or_default();
                if let Ok(kind) = serde_json::from_value::<PresetKind>(json!(what)) {
                    let mut base = serde_json::to_value(ovs_project::presets::default_settings(
                        kind,
                        ovs_project::item_key_frame(&item, 0),
                        fps,
                    ))
                    .unwrap_or_default();
                    let (s, ch) = match preset_of(&mut base, kind) {
                        Ok(x) => x,
                        Err(e) => return Ok(fail(e)),
                    };
                    let fx_id = ovs_project::new_id("fx");
                    list.push(
                        json!({"id": fx_id, "effect": kind, "on": true, "settings": s, "channels": ch}),
                    );
                    json!({"effect": fx_id})
                } else {
                    if !(what.starts_with("builtin:")
                        || what.starts_with("kept:")
                        || what.starts_with("effects/"))
                    {
                        return Ok(fail(format!("Invalid: {EFFECT_FORMS}")));
                    }
                    // The edit's run is checked before anything is copied into the project.
                    if let Err(m) = self.pick_run(a) {
                        return Ok(fail(m));
                    }
                    // The settings are checked against the page's header, read where it is (nothing copied yet), so
                    // a refusal leaves no copy behind.
                    let header = match self.page_header(c, &what, false).await? {
                        Ok(h) => h,
                        Err(e) => return Ok(e),
                    };
                    let defaults =
                        serde_json::to_value(ovs_project::effect_page::default_settings(&header))
                            .unwrap_or_default();
                    let settings = match page_settings(&header, defaults, given) {
                        Ok(s) => s,
                        Err(e) => return Ok(fail(e)),
                    };
                    // Copied into the project (a project path answers itself).
                    let body = json!({"use": what, "actor": self.actor()});
                    let used = c.request("POST", "/api/effects/use", Some(&body)).await?;
                    let path = used["path"].as_str().unwrap_or_default().to_string();
                    let fx_id = ovs_project::new_id("fx");
                    list.push(
                        json!({"id": fx_id, "effect": path, "on": true, "settings": settings}),
                    );
                    json!({"effect": fx_id, "path": path})
                }
            }
            "set_effect" => {
                let fx_id = arg_str(a, "id").unwrap_or_default();
                let Some(pos) = list.iter().position(|e| e["id"] == fx_id.as_str()) else {
                    return Ok(fail(format!(
                        "Invalid: {id} has no effect {fx_id}. Its effects: {}.",
                        effect_ids(&list)
                    )));
                };
                let mut fx = list[pos].clone();
                if given.is_some() {
                    match serde_json::from_value::<PresetKind>(fx["effect"].clone()) {
                        Ok(kind) => {
                            let mut base = fx["settings"].clone();
                            match preset_of(&mut base, kind) {
                                Ok((s, ch)) => {
                                    fx["settings"] = json!(s);
                                    fx["channels"] = ch;
                                }
                                Err(e) => return Ok(fail(e)),
                            }
                        }
                        Err(_) => {
                            let path = fx["effect"].as_str().unwrap_or_default().to_string();
                            let header = match self.page_header(c, &path, true).await? {
                                Ok(h) => h,
                                Err(e) => return Ok(e),
                            };
                            match page_settings(&header, fx["settings"].clone(), given) {
                                Ok(s) => fx["settings"] = s,
                                Err(e) => return Ok(fail(e)),
                            }
                        }
                    }
                }
                if let Some(on) = a.get("on").and_then(Value::as_bool) {
                    fx["on"] = json!(on);
                }
                list[pos] = fx.clone();
                if let Some(i) = arg_num(a, "index") {
                    let fx = list.remove(pos);
                    let at = (i as usize).min(list.len());
                    list.insert(at, fx);
                }
                json!({"effect": fx_id})
            }
            _ => {
                let fx_id = arg_str(a, "id").unwrap_or_default();
                let before = list.len();
                list.retain(|e| e["id"] != fx_id.as_str());
                if list.len() == before {
                    return Ok(fail(format!("Invalid: {id} has no effect {fx_id}.")));
                }
                json!({"removed": fx_id})
            }
        };
        let op = json!({"op": "setItem", "sequence": seq, "item": id, "patch": {"effects": list}, "expect": version});
        let mut r = self.apply(c, a, vec![op]).await?;
        if r.is_error != Some(true) {
            r.content.push(ContentBlock::text(compact(&extra)));
        }
        Ok(r)
    }

    /// The refusal for a clip that is sound only (its asset is audio, or it is on an audio track), in the words of the
    /// render's preflight (`EffectOnSound`); `None` for a clip of a picture.
    async fn sound_only<C: Core>(
        &self,
        c: &C,
        seq: &str,
        id: &str,
        clip: &ovs_project::ClipItem,
    ) -> Result<Option<CallToolResult>, ClientError> {
        let mut sound = self.project(c).await?["assets"][clip.asset.as_str()]["kind"] == "audio";
        if !sound {
            let sq = c
                .request("GET", &format!("/api/sequence/{}", enc(seq)), None)
                .await?;
            sound = sq["tracks"].as_array().into_iter().flatten().any(|t| {
                t["kind"] == "audio"
                    && t["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|i| i["id"] == id)
            });
        }
        Ok(sound.then(|| {
            fail(format!(
                "Invalid: the clip {id} is sound only: effects go on video and image clips."
            ))
        }))
    }

    /// The header of effect page `path` (a project path, or a `builtin:`/`kept:` value), read from its source
    /// (`GET /api/effects/source`): nothing is copied. Err: a tool error saying the page cannot be read and, for a page
    /// already on a clip (`on_clip`), what to do.
    pub(crate) async fn page_header<C: Core>(
        &self,
        c: &C,
        path: &str,
        on_clip: bool,
    ) -> Result<Result<EffectHeader, CallToolResult>, ClientError> {
        let src = match c
            .request(
                "GET",
                &format!("/api/effects/source?use={}", enc(path)),
                None,
            )
            .await
        {
            Ok(s) => s,
            Err(ClientError::Core(e)) if !on_clip && matches!(e.status, 400 | 404) => {
                return Ok(Err(fail(format!("Invalid: {}", e.message))));
            }
            Err(ClientError::Core(e)) if matches!(e.status, 400 | 404) => {
                return Ok(Err(fail(format!(
                    "Invalid: the effect page {path} cannot be read ({}). Write it again with write_effect, or take it off with remove_effect.",
                    e.message
                ))));
            }
            Err(e) => return Err(e),
        };
        Ok(ovs_project::effect_page::parse_effect_header(
            src["source"].as_str().unwrap_or_default(),
        )
        .map_err(|m| fail(format!("Invalid: {path}: {m}. Fix it with write_effect."))))
    }

    /// `set_keys effects.<id>.<setting>`: keys (or a plain number) for a number setting of an effect page on the clip,
    /// in the clip's key time like every clip key; the values are checked against the page's header.
    async fn page_effect_keys<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
        (seq, id): (&str, &str),
        (item, version): (&ovs_project::Item, Value),
        (fx_id, setting): (&str, &str),
        value: Value,
    ) -> Result<CallToolResult, ClientError> {
        use ovs_project::effect_page::SettingKind;
        let ovs_project::Item::Clip(clip) = item else {
            return Ok(fail(format!(
                "Invalid: {id} is not a clip; effects and their keys are on clips."
            )));
        };
        if let Some(refusal) = self.sound_only(c, seq, id, clip).await? {
            return Ok(refusal);
        }
        let mut list: Vec<Value> = serde_json::to_value(&clip.effects)
            .ok()
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();
        let Some(pos) = list.iter().position(|e| e["id"] == fx_id) else {
            return Ok(fail(format!(
                "Invalid: {id} has no effect {fx_id}. Its effects: {}.",
                effect_ids(&list)
            )));
        };
        let Some(path) = list[pos]["effect"]
            .as_str()
            .filter(|p| p.contains('/'))
            .map(str::to_string)
        else {
            return Ok(fail(format!(
                "Invalid: {fx_id} is the built-in {}; a built-in look's settings take no keys. set_effect changes them; add_effect it again for another moment.",
                list[pos]["effect"].as_str().unwrap_or("look")
            )));
        };
        let header = match self.page_header(c, &path, true).await? {
            Ok(h) => h,
            Err(e) => return Ok(e),
        };
        let Some(spec) = header.settings.iter().find(|s| s.name == setting) else {
            let names: Vec<&str> = header.settings.iter().map(|s| s.name.as_str()).collect();
            return Ok(fail(format!(
                "Invalid: {setting} is not a setting of {path}; its settings: {}.",
                if names.is_empty() {
                    "none".to_string()
                } else {
                    names.join(", ")
                }
            )));
        };
        if !matches!(spec.kind, SettingKind::Number { .. }) {
            return Ok(fail(format!(
                "Invalid: {setting} of {path} is not a number, and only number settings change over time. set_effect sets it."
            )));
        }
        let mut one = Map::new();
        one.insert(setting.to_string(), value.clone());
        if let Err(e) = check_page(&header, &Value::Object(one)) {
            return Ok(fail(e));
        }
        list[pos]["settings"][setting] = value;
        let op = json!({"op": "setItem", "sequence": seq, "item": id, "patch": {"effects": list}, "expect": version});
        self.apply(c, a, vec![op]).await
    }

    async fn item_tool<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
        build: impl FnOnce(&str, Value, f64) -> Value,
    ) -> Result<CallToolResult, ClientError> {
        let (fps, main) = self.fps_info(c).await?;
        let seq = arg_str(a, "sequence").unwrap_or(main);
        let item = arg_str(a, "item").unwrap_or_default();
        let version = self.expected_version(c, &seq, &item).await?;
        let op = build(&seq, version, fps);
        self.apply(c, a, vec![op]).await
    }

    async fn run<C: Core>(
        &self,
        name: &str,
        a: &Map<String, Value>,
        c: &C,
    ) -> Result<CallToolResult, ClientError> {
        let seq_or = |p: &Value| {
            arg_str(a, "sequence")
                .unwrap_or_else(|| p["mainSequence"].as_str().unwrap_or_default().to_string())
        };
        let fps_of = |p: &Value| p["fps"].as_f64().unwrap_or(30.0);
        match name {
            "get_project" => Ok(json_result(&c.request("GET", "/api/project", None).await?)),
            "edit_timelines" => self.edit_timelines(c, a).await,
            "list_projects" => {
                if let Some(dir) = arg_str(a, "remove") {
                    let r = c
                        .request("POST", "/api/recent/remove", Some(&json!({ "dir": dir })))
                        .await?;
                    if r["removed"] != true {
                        return Ok(fail(format!(
                            "NotFound: {dir} is not in the list. Take dir from list_projects."
                        )));
                    }
                }
                if let Some(find) = a.get("find") {
                    c.request("POST", "/api/recent/find", Some(find)).await?;
                }
                let mut v = c.request("GET", "/api/recent", None).await?;
                v["open"] = match c.request("GET", "/api/project", None).await {
                    Ok(p) => p["dir"].clone(),
                    Err(ClientError::Core(e)) if e.code == "NoProject" => Value::Null,
                    Err(e) => return Err(e),
                };
                Ok(json_result(&v))
            }
            "new_project" if a.contains_key("copyOf") => {
                if !a.contains_key("dir") {
                    return Ok(fail(
                        "Invalid: a copy needs dir, the new or empty folder it goes into.".to_string(),
                    ));
                }
                if a.contains_key("files") {
                    return Ok(fail(
                        "Invalid: files are for a new project, not for a copy (copyOf).".to_string(),
                    ));
                }
                let mut body = json!({"to": arg(a, "dir"), "actor": self.actor()});
                for k in ["name", "media"] {
                    if let Some(v) = a.get(k) {
                        body[k] = v.clone();
                    }
                }
                if let Some(d) = arg_str(a, "copyOf").filter(|d| d != "open") {
                    body["dir"] = json!(d);
                }
                let mut r = c.request("POST", "/api/project/copy", Some(&body)).await?;
                let mut next = "The copy is made and not opened: the open project and your run stay as they are. open_project opens it.".to_string();
                let left: Vec<&str> = ["fps", "width", "height"]
                    .into_iter()
                    .filter(|k| a.contains_key(*k))
                    .collect();
                if !left.is_empty() {
                    r["ignored"] = json!(left);
                    next.push_str(" A copy keeps the original's fps and size: for another shape use edit_timelines (duplicate with width and height).");
                }
                r["next"] = json!(next);
                Ok(json_result(&r))
            }
            "open_project" | "new_project" => {
                let mut body = json!({"actor": self.actor()});
                if let Some(d) = a.get("dir") {
                    body["dir"] = d.clone();
                }
                let path = if name == "new_project" {
                    if !["dir", "name", "files"].iter().any(|k| a.contains_key(*k)) {
                        return Ok(fail(
                            "Invalid: give the project a name, or files to make it of.".to_string(),
                        ));
                    }
                    for k in ["name", "fps", "width", "height", "files"] {
                        if let Some(v) = a.get(k) {
                            body[k] = v.clone();
                        }
                    }
                    "/api/project/create"
                } else {
                    "/api/project/open"
                };
                let r = c.request("POST", path, Some(&body)).await?;
                // Another project: what this session remembered (fps, main sequence, item versions) is about the old one.
                self.forget_project();
                let mut sequences = vec![];
                for id in r["project"]["sequenceIds"].as_array().into_iter().flatten() {
                    let path = format!("/api/sequence/{}", enc(id.as_str().unwrap_or_default()));
                    // The project is open by now: a sequence that cannot be read is only missing from the summary.
                    if let Ok(s) = c.request("GET", &path, None).await {
                        sequences.push(s);
                    }
                }
                let mut said = project_summary(&r, &sequences);
                if r["refused"].as_array().is_some_and(|l| !l.is_empty()) {
                    said["refused"] = r["refused"].clone();
                }
                Ok(json_result(&said))
            }
            "get_timeline" => {
                let p = self.project(c).await?;
                let query = {
                    let mut q = form_urlencoded::Serializer::new(String::new());
                    if let Some(s) = arg_num(a, "startSec") {
                        q.append_pair("start", &frames(s, fps_of(&p)).to_string());
                    }
                    if let Some(s) = arg_num(a, "endSec") {
                        q.append_pair("end", &frames(s, fps_of(&p)).to_string());
                    }
                    q.finish()
                };
                let path = format!("/api/sequence/{}?{query}", enc(&seq_or(&p)));
                let mut seq = c.request("GET", &path, None).await?;
                self.note_items(&seq);
                add_tags(&mut seq);
                add_seconds(&mut seq, fps_of(&p));
                // Of the whole video, however little of it was asked for.
                let part = a.contains_key("startSec") || a.contains_key("endSec");
                let whole = match part {
                    true => Some(self.sequence(c, &seq_or(&p)).await?),
                    false => None,
                };
                if let Some(chapters) = chapters_told(whole.as_ref().unwrap_or(&seq), fps_of(&p)) {
                    seq["chapters"] = chapters;
                }
                Ok(json_result(&seq))
            }
            "get_frame" => {
                let p = self.project(c).await?;
                let Some(at) = arg_num(a, "atSec") else {
                    return self.frame_sheet(c, a, &seq_or(&p), fps_of(&p)).await;
                };
                if ["atSecs", "startSec", "endSec", "count"].iter().any(|k| a.contains_key(*k)) {
                    return Ok(fail("Invalid: atSec is one moment. Leave it out for several (atSecs, or startSec, endSec and count)."));
                }
                let at = frames(at, fps_of(&p));
                if let Some(item) = arg_str(a, "picked") {
                    return crate::colour::picked_frame(c, &seq_or(&p), &item, at).await;
                }
                let png = c.frame(Some(&seq_or(&p)), at, None).await?;
                Ok(ok_result(vec![ContentBlock::image(
                    base64::engine::general_purpose::STANDARD.encode(png),
                    "image/png",
                )]))
            }
            "list_assets" => {
                let p = self.project(c).await?;
                self.list_assets(c, a, &p).await
            }
            "move_to_folder" => self.move_to_folder(c, a).await,
            "edit_folder" => self.edit_folder(c, a).await,
            "remove_media" => self.media_request(c, a, "remove", &["assets"]).await,
            "relink_media" => {
                self.media_request(c, a, "relink", &["asset", "path", "apply", "others"])
                    .await
            }
            "import_media" => {
                let paths = arg(a, "paths");
                let mut paths = paths.as_array().into_iter().flatten().filter_map(Value::as_str);
                if let Some(p) = paths.find(|p| is_subtitles(p)) {
                    return Ok(fail(format!(
                        "Invalid: {p} holds subtitles, not media: set_captions with file brings it in as captions."
                    )));
                }
                let run = match self.pick_run(a) {
                    Ok(r) => r,
                    Err(m) => return Ok(fail(m)),
                };
                let mut body = json!({"paths": arg(a, "paths"), "actor": self.actor()});
                if let Some(r) = run {
                    body["runId"] = json!(r);
                }
                Ok(json_result(
                    &c.request("POST", "/api/import", Some(&body)).await?,
                ))
            }
            "get_pending_edits" => self.pending_edits(c).await,
            "get_recovery" => {
                let mut v = c.request("GET", "/api/recovery", None).await?;
                v["next"] = json!(recovery_next(&v));
                Ok(json_result(&v))
            }
            "resolve_pending_edit" => {
                let id = arg_str(a, "id").unwrap_or_default();
                let body = json!({"resolution": arg(a, "note"), "actor": self.actor()});
                Ok(json_result(
                    &c.request(
                        "POST",
                        &format!("/api/comments/{}/resolve", enc(&id)),
                        Some(&body),
                    )
                    .await?,
                ))
            }
            "begin_run" => {
                // Other open runs stay open: subagents of one agent work in parallel on this connection.
                let body = json!({"actor": self.actor(), "description": arg(a, "description"),
                    "side": self.side, "session": self.id});
                let run = c.request("POST", "/api/runs", Some(&body)).await?;
                if let Some(id) = run["id"].as_str() {
                    self.runs.lock().unwrap().push(id.to_string());
                    if let Some(t) = run["timeline"].as_str() {
                        self.works_on(id, t);
                    }
                }
                Ok(json_result(&run))
            }
            "end_run" => {
                let id = match self.pick_run(a) {
                    Ok(Some(id)) => id,
                    Ok(None) => return Ok(fail("No run is active; call begin_run first.")),
                    Err(e) => return Ok(fail(e)),
                };
                let ended = c
                    .request("POST", &format!("/api/runs/{}/end", enc(&id)), None)
                    .await;
                // One the core did not end stays open here too, to be ended again.
                let gone = |e: &ClientError| e.core().is_some_and(|c| c.status == 404);
                let mut on = None;
                if ended.as_ref().map_or_else(gone, |_| true) {
                    self.runs.lock().unwrap().retain(|r| r != &id);
                    on = self.timelines.lock().unwrap().remove(&id);
                }
                let mut run = ended?;
                if let Some(b) = self.black_gaps(c, on, (0.0, f64::INFINITY)).await {
                    run["black"] = b;
                }
                Ok(json_result(&run))
            }
            "undo_run" => {
                let mut body = Map::new();
                body.insert("runId".into(), arg(a, "runId"));
                if a.get("force").and_then(Value::as_bool) == Some(true) {
                    body.insert("force".into(), Value::Bool(true));
                }
                body.insert("actor".into(), self.actor());
                Ok(json_result(
                    &c.request("POST", "/api/undo", Some(&Value::Object(body)))
                        .await?,
                ))
            }
            "add_clip" => self.add_clip(c, a).await,
            "add_scene" => {
                let (src, card) = match arg_str(a, "example") {
                    Some(name) => {
                        let n = percent_encoding::utf8_percent_encode(
                            &name,
                            percent_encoding::NON_ALPHANUMERIC,
                        );
                        let path = format!("/api/scene-examples/{n}/use");
                        match c.request("POST", &path, Some(&json!({}))).await {
                            Ok(v) => (v["src"].as_str().unwrap_or_default().to_string(), v),
                            Err(ClientError::Core(e)) if e.status == 404 => {
                                return Ok(fail(e.message));
                            }
                            Err(e) => return Err(e),
                        }
                    }
                    None => match arg_str(a, "src") {
                        Some(s) => (scene_path(&s), Value::Null),
                        None => return Ok(fail("Invalid: give src or example.".to_string())),
                    },
                };
                let p = self.project(c).await?;
                let fps = fps_of(&p);
                let start = frames(arg_num(a, "startSec").unwrap_or(0.0), fps);
                let duration = frames(arg_num(a, "durationSec").unwrap_or(0.0), fps).max(1);
                // An example starts from its own props; those given go over them.
                let mut props = card["props"].as_object().cloned().unwrap_or_default();
                if let Some(given) = a.get("props").and_then(Value::as_object) {
                    props.extend(given.clone());
                }
                let track = match self.track_of(c, &seq_or(&p), &arg(a, "track")).await? {
                    Ok(t) => t,
                    Err(e) => return Ok(e),
                };
                let mut op = json!({"op": "addItem", "sequence": seq_or(&p), "track": track.id, "item": {
                    "type": "scene", "start": start, "src": src, "duration": duration, "props": props,
                    "transform": transform(),
                }});
                // Where in the scene the item starts (absent: its beginning).
                let in_f = frames(arg_num(a, "inSec").unwrap_or(0.0), fps);
                if in_f > 0 {
                    op["item"]["in"] = json!(in_f);
                }
                self.apply_with(c, a, vec![op], track.extra()).await
            }
            "write_scene" => {
                let full = scene_path(&arg_str(a, "path").unwrap_or_default());
                let body = json!({"path": full, "source": arg(a, "source")});
                Ok(json_result(
                    &c.request("POST", "/api/scenes", Some(&body)).await?,
                ))
            }
            "add_caption" => {
                let p = self.project(c).await?;
                let fps = fps_of(&p);
                let seq_id = seq_or(&p);
                let start = frames(arg_num(a, "startSec").unwrap_or(0.0), fps);
                let duration = frames(arg_num(a, "durationSec").unwrap_or(0.0), fps).max(1);
                let mut ops = Vec::new();
                let track = match arg_str(a, "track").filter(|t| !t.is_empty()) {
                    Some(t) => match self.track_of(c, &seq_id, &Value::String(t)).await? {
                        Ok(t) => t,
                        Err(e) => return Ok(e),
                    },
                    None => {
                        let sq = self.sequence(c, &seq_id).await?;
                        match caption_track(&sq, start, start + duration, fps) {
                            Ok(Some(t)) => t,
                            Ok(None) => {
                                let (new, track) = new_track(&sq, "caption", None, size_of(&p, &sq));
                                ops.extend(new);
                                track
                            }
                            Err(e) => return Ok(fail(e)),
                        }
                    }
                };
                if ops.is_empty() {
                    // The first line of a track gives it a look (as `set_captions` and the studio do).
                    let sq = self.sequence(c, &seq_id).await?;
                    let there = crate::timeline::tracks_of(&sq).iter().find(|t| t["id"] == track.id.as_str());
                    let bare = |t: &Value| {
                        t["kind"] == "caption"
                            && t["look"].is_null()
                            && t["items"].as_array().is_some_and(Vec::is_empty)
                    };
                    if there.is_some_and(bare) {
                        let (w, h) = size_of(&p, &sq);
                        ops.push(json!({"op": "setTrack", "sequence": seq_id, "track": track.id,
                            "patch": {"look": ovs_project::CaptionLook::fresh(w, h)}}));
                    }
                }
                ops.push(json!({"op": "addItem", "sequence": seq_id, "track": track.id, "item": {
                    "type": "caption", "start": start, "duration": duration, "text": arg(a, "text"), "style": "default",
                }}));
                self.apply_with(c, a, ops, track.extra()).await
            }
            "move_item" => {
                // A track is looked up first (only then: the plain move stays one lookup).
                let (fps, main) = self.fps_info(c).await?;
                let seq = arg_str(a, "sequence").filter(|s| !s.is_empty()).unwrap_or(main);
                let track = match arg_str(a, "track").filter(|t| !t.is_empty()) {
                    Some(t) => match self.track_of(c, &seq, &Value::String(t)).await? {
                        Ok(t) => Some(t),
                        Err(e) => return Ok(e),
                    },
                    None => None,
                };
                let item = arg_str(a, "item").unwrap_or_default();
                let version = self.expected_version(c, &seq, &item).await?;
                let mut op = json!({"op": "moveItem", "sequence": seq, "item": item,
                    "start": frames(arg_num(a, "startSec").unwrap_or(0.0), fps), "expect": version});
                if let Some(t) = &track {
                    op["track"] = json!(t.id);
                }
                let extra = track.map(|t| t.extra()).unwrap_or_default();
                self.apply_with(c, a, vec![op], extra).await
            }
            "trim_item" => {
                self.item_tool(c, a, |seq, v, fps| {
                    json!({"op": "trimItem", "sequence": seq, "item": arg(a, "item"), "edge": arg(a, "edge"),
                        "to": frames(arg_num(a, "toSec").unwrap_or(0.0), fps), "expect": v})
                })
                .await
            }
            "split_item" if a.contains_key("holdSec") => self.hold_frame(c, a).await,
            "save_frame" => self.save_frame(c, a).await,
            "split_item" => {
                self.item_tool(c, a, |seq, v, fps| {
                    json!({"op": "splitItem", "sequence": seq, "item": arg(a, "item"),
                        "at": frames(arg_num(a, "atSec").unwrap_or(0.0), fps), "expect": v})
                })
                .await
            }
            "delete_item" => {
                self.item_tool(c, a, |seq, v, _| {
                    json!({"op": "deleteItem", "sequence": seq, "item": arg(a, "item"), "expect": v})
                })
                .await
            }
            "set_volume" => {
                self.item_tool(c, a, |seq, v, _| {
                    json!({"op": "setItem", "sequence": seq, "item": arg(a, "item"),
                        "patch": {"volumeDb": arg(a, "db")}, "expect": v})
                })
                .await
            }
            // Even sound on request: the core measures each clip over the part it plays; the volumes go in as one edit.
            "level_audio" => {
                let mut body = json!({});
                for k in ["items", "sequence"] {
                    if let Some(v) = a.get(k).filter(|v| !v.is_null()) {
                        body[k] = v.clone();
                    }
                }
                let mut track = Value::Null;
                if let Some(t) = a.get("track").filter(|v| !v.is_null()) {
                    let seq = self.sequence_arg(c, a).await?;
                    match self.track_of(c, &seq, t).await? {
                        Ok(t) => {
                            body["track"] = json!(t.id);
                            track = t.json();
                        }
                        Err(e) => return Ok(e),
                    }
                }
                let target = arg_num(a, "targetLufs").unwrap_or(-20.0);
                let m = match c.request("POST", "/api/audio/loudness", Some(&body)).await {
                    Ok(m) => m,
                    Err(ClientError::Core(e)) if matches!(e.status, 400 | 404) => return Ok(fail(e.message)),
                    Err(e) => return Err(e),
                };
                let seq = m["sequence"].clone();
                let mut ops = Vec::new();
                let mut levelled = Vec::new();
                let mut skipped: Vec<Value> = m["skipped"].as_array().cloned().unwrap_or_default();
                for it in m["items"].as_array().into_iter().flatten() {
                    let (Some(lufs), Some(peak)) = (it["lufs"].as_f64(), it["truePeak"].as_f64()) else { continue };
                    if lufs <= -69.0 {
                        skipped.push(json!({ "item": it["item"], "why": "silent" }));
                        continue;
                    }
                    let v = ((target - lufs).min(-1.5 - peak) * 10.0).round() / 10.0;
                    let diff = v - it["volumeDb"].as_f64().unwrap_or(0.0);
                    if diff.abs() >= 0.3 {
                        // A keyed volume (a fade) moves every key by the same dB, so its loudest key lands on `v`
                        // and the fade stays; it is never flattened to one number.
                        let volume = match it["keys"].as_array() {
                            Some(keys) => {
                                let mut keys = keys.clone();
                                for k in &mut keys {
                                    let moved = k["v"].as_f64().unwrap_or(0.0) + diff;
                                    k["v"] = json!((moved * 1e6).round() / 1e6);
                                }
                                json!({ "keys": keys })
                            }
                            None => json!(v),
                        };
                        let mut op = json!({ "op": "setItem", "sequence": seq, "item": it["item"], "patch": { "volumeDb": volume } });
                        // Measuring takes a while: a volume the user set meanwhile is not written over.
                        if it["version"].is_number() {
                            op["expect"] = it["version"].clone();
                        }
                        ops.push(op);
                    }
                    levelled.push(json!({ "item": it["item"], "fromLufs": lufs, "volumeDb": v }));
                }
                let mut summary = json!({ "targetLufs": target, "levelled": levelled, "skipped": skipped });
                if track.is_object() {
                    summary["track"] = track;
                }
                if ops.is_empty() {
                    let mut out = summary;
                    out["next"] = json!("Nothing to change: every clip already plays at that loudness, or none has sound.");
                    return Ok(json_result(&out));
                }
                let mut r = self.apply(c, a, ops).await?;
                if r.is_error != Some(true) {
                    r.content.insert(0, ContentBlock::text(compact(&summary)));
                }
                Ok(r)
            }
            "set_transform" => {
                self.item_tool(c, a, |seq, v, _| {
                    let mut t = Map::new();
                    for k in [
                        "x", "y", "scale", "rotation", "opacity", "scaleX", "scaleY", "anchorX", "anchorY", "cropLeft",
                        "cropRight", "cropTop", "cropBottom", "flipX", "flipY", "blend",
                    ] {
                        if let Some(n) = a.get(k) {
                            t.insert(k.into(), n.clone());
                        }
                    }
                    json!({"op": "setItem", "sequence": seq, "item": arg(a, "item"),
                        "patch": {"transform": t}, "expect": v})
                })
                .await
            }
            "set_keys" => self.set_keys(c, a).await,
            "set_chroma_key" => self.set_chroma_key(c, a).await,
            "set_shape_masks" => self.set_shape_masks(c, a).await,
            "set_steady" | "track_object" | "reframe" => self.track_tool(name, c, a).await,
            "set_speed" => self.set_speed(c, a).await,
            n if crate::colour::TOOLS.contains(&n) => self.colour_tool(n, c, a).await,
            "add_effect" | "set_effect" | "remove_effect" => self.effect_tool(name, c, a).await,
            // Effect pages (stage 3). The effect routes refuse keys they do not know: no runId (a page is a file, not
            // an edit of the timeline).
            "write_effect" => {
                let source = arg_str(a, "source").unwrap_or_default();
                // The header is checked here first: the answer then says how its line is written.
                let header = match ovs_project::effect_page::parse_effect_header(&source) {
                    Ok(h) => h,
                    Err(m) => return Ok(fail(format!("Invalid: source: {m}"))),
                };
                let body = json!({"path": arg(a, "path"), "source": source, "actor": self.actor()});
                let w = c.request("POST", "/api/effects/write", Some(&body)).await?;
                let path = w["path"].as_str().unwrap_or_default();
                if ovs_project::effect_page::is_cut_page(&header) {
                    return Ok(json_result(&json!({
                        "path": path, "version": w["version"],
                        "next": format!(
                            "It is a transition: put it on a cut with set_transition({{\"items\": [...], \"kind\": \"{path}\"}}) \
                             and check it with get_frame at three moments; cuts that already have it show the new page. \
                             It draws clips, not scenes (get_guide(\"effects\"), On a scene)."
                        ),
                    })));
                }
                Ok(json_result(&json!({
                    "path": path, "version": w["version"],
                    "next": format!(
                        "Put it on a clip with add_effect({{\"item\": ..., \"effect\": \"{path}\"}}) and check it with \
                         get_frame; clips that already have it show the new page."
                    ),
                })))
            }
            "list_effects" => match arg_str(a, "name") {
                Some(n) => Ok(json_result(
                    &c.request("GET", &format!("/api/effects/source?use={}", enc(&n)), None)
                        .await?,
                )),
                None => Ok(json_result(&c.request("GET", "/api/effects", None).await?)),
            },
            "keep_effect" => {
                let body = json!({"path": arg(a, "path"), "actor": self.actor()});
                Ok(json_result(
                    &c.request("POST", "/api/effects/keep", Some(&body)).await?,
                ))
            }
            "set_track" => self.set_track(c, a).await,
            // The sound part (sound.rs).
            "set_master" => self.set_master(c, a).await,
            "set_sound" => self.set_sound(c, a).await,
            "remove_noise" => self.remove_noise(c, a).await,
            "set_ducking" => self.set_ducking(c, a).await,
            "mark_beats" => self.mark_beats(c, a).await,
            "measure_loudness" => self.measure_loudness(c, a).await,
            "find_pauses" => self.find_pauses(c, a).await,
            "set_loudness" => self.set_loudness(c, a).await,
            "move_track" => self.move_track(c, a).await,
            "delete_track" => self.delete_track(c, a).await,
            "ripple_delete" => self.ripple_delete(c, a).await,
            "cut_range" => self.cut_range(c, a).await,
            "set_captions" if a.contains_key("file") => self.import_captions(c, a).await,
            "set_captions" => self.set_captions(c, a).await,
            "export_captions" => self.export_captions(c, a).await,
            "close_gap" => self.close_gap(c, a).await,
            "insert_gap" => self.insert_gap(c, a).await,
            "move_items" => self.move_items(c, a).await,
            "duplicate_items" => self.duplicate_items(c, a).await,
            "copy_settings" => self.copy_settings(c, a).await,
            "replace_clip" => self.replace_clip(c, a).await,
            "detach_audio" => self.detach_audio(c, a).await,
            "set_transition" => self.set_transition(c, a).await,
            "remove_transition" => self.remove_transition(c, a).await,
            "set_fade" => self.set_fade(c, a).await,
            // Both lie over what is beneath them, so they find their track the same way.
            "add_blur" | "add_adjustment" => {
                let blur = name == "add_blur";
                let p = self.project(c).await?;
                let fps = fps_of(&p);
                let seq_id = seq_or(&p);
                let start = frames(arg_num(a, "startSec").unwrap_or(0.0), fps);
                let duration = frames(arg_num(a, "durationSec").unwrap_or(0.0), fps).max(1);
                let mut ops = Vec::new();
                let track = match arg_str(a, "track").filter(|t| !t.is_empty()) {
                    Some(t) => match self.track_of(c, &seq_id, &Value::String(t)).await? {
                        Ok(t) => t,
                        Err(e) => return Ok(e),
                    },
                    None => {
                        let sq = self.sequence(c, &seq_id).await?;
                        blur_track(&sq, start, start + duration).unwrap_or_else(|| {
                            let called = if blur { "Blur" } else { "Adjustment" };
                            let (new, track) = new_track(&sq, "video", Some(called), size_of(&p, &sq));
                            ops.extend(new);
                            track
                        })
                    }
                };
                let item = if blur {
                    json!({
                        "type": "blur", "start": start, "duration": duration, "region": arg(a, "region"),
                        "kind": arg_str(a, "kind").unwrap_or_else(|| "blur".into()),
                        "strength": a.get("strength").cloned().unwrap_or(json!(20)),
                    })
                } else {
                    let mut item =
                        json!({"type": "adjustment", "start": start, "duration": duration});
                    if let Some(color) = a.get("color").filter(|v| !v.is_null()) {
                        item["color"] = color.clone();
                    }
                    item
                };
                ops.push(
                    json!({"op": "addItem", "sequence": seq_id, "track": track.id, "item": item}),
                );
                self.apply_with(c, a, ops, track.extra()).await
            }
            "set_blur" => {
                let mut patch = Map::new();
                for k in ["region", "kind", "strength"] {
                    if let Some(v) = a.get(k) {
                        patch.insert(k.into(), v.clone());
                    }
                }
                if patch.is_empty() {
                    return Ok(fail("Invalid: give region, kind or strength to change."));
                }
                self.item_tool(c, a, |seq, v, _| {
                    json!({"op": "setItem", "sequence": seq, "item": arg(a, "item"), "patch": patch, "expect": v})
                })
                .await
            }
            "add_marker" => {
                let p = self.project(c).await?;
                let at = frames(arg_num(a, "atSec").unwrap_or(0.0), fps_of(&p));
                let kind = arg_str(a, "kind").unwrap_or_else(|| "marker".into());
                let mut marker = json!({"at": at, "label": arg(a, "label"), "kind": kind});
                if let Some(v) = a.get("color") {
                    marker["color"] = v.clone();
                }
                let op = json!({"op": "addMarker", "sequence": seq_or(&p), "marker": marker});
                self.apply(c, a, vec![op]).await
            }
            "set_marker" => self.set_marker(c, a).await,
            "delete_marker" => {
                let seq = self.sequence_arg(c, a).await?;
                let op = json!({"op": "removeMarker", "sequence": seq, "marker": arg(a, "marker")});
                self.apply(c, a, vec![op]).await
            }
            "add_track" => {
                let p = self.project(c).await?;
                let sq = self.sequence(c, &seq_or(&p)).await?;
                let kind = arg_str(a, "kind").unwrap_or_default();
                let name = arg_str(a, "name").filter(|s| !s.is_empty());
                let (ops, t) = new_track(&sq, &kind, name.as_deref(), size_of(&p, &sq));
                let r = self.apply(c, a, ops).await?;
                if r.is_error == Some(true) {
                    return Ok(r);
                }
                Ok(json_result(&json!({"id": t.id, "tag": t.tag, "kind": kind, "name": t.name, "sequence": sq["id"]})))
            }
            "list_models" => {
                let r = c.request("GET", "/api/models", None).await?;
                // What each takes, when asked for the ones that are here.
                let sizes = if a.get("installed").and_then(Value::as_bool) == Some(true) {
                    let s = c.request("GET", "/api/models/storage", None).await;
                    s.unwrap_or_default()
                } else {
                    Value::Null
                };
                Ok(text(crate::models::list(&r, a, CHOOSING, &sizes)))
            }
            "find_models" => {
                // The model collection's list, when it is a day old, comes first.
                let mut q = vec!["wait=1".to_string()];
                for (arg, key) in [
                    ("capability", "capability"),
                    ("query", "q"),
                    ("source", "source"),
                    ("sort", "sort"),
                ] {
                    if let Some(v) = arg_str(a, arg).filter(|s| !s.is_empty()) {
                        q.push(format!("{key}={}", enc(&v)));
                    }
                }
                let r = c
                    .request("GET", &format!("/api/models/store?{}", q.join("&")), None)
                    .await?;
                let mut cards: Vec<Value> = r["cards"].as_array().cloned().unwrap_or_default();
                let fit = |m: &Value| match m["verdict"]["status"].as_str() {
                    Some("ready") => 0,
                    Some("installable") => 1,
                    Some("slow") => 2,
                    _ => 3,
                };
                match arg_str(a, "sort").as_deref() {
                    // Newest first among the ones that run here; verified ones get no head start. A Hugging Face
                    // repository nobody has liked yet (a re-upload of the day) is left out: a real agent saw only
                    // those and went back to the verified model (2026-12-14).
                    Some("newest") => {
                        cards.retain(|m| {
                            m["source"] != "huggingface" || m["likes"].as_u64().unwrap_or(0) >= MIN_NEW_LIKES
                        });
                        cards.sort_by_key(|m| {
                            (
                                fit(m),
                                std::cmp::Reverse(m["createdAt"].as_str().map(str::to_string)),
                            )
                        })
                    }
                    // Hugging Face's trending order, kept among the ones that run here.
                    Some("trending") => cards.sort_by_key(|m| fit(m)),
                    _ => cards.sort_by_key(|m| {
                        let verified = m["source"] != "verified";
                        // Of the collection's, one that ran on this kind of PC before one nobody tried here.
                        let untried = m["collection"]["build"]["state"] == "not-tried" && fit(m) != 0;
                        (verified, fit(m) == 3, untried, fit(m), std::cmp::Reverse(m["downloads"].as_u64().unwrap_or(0)))
                    }),
                }
                // Asked for nothing in particular: what is installed, and how many there are for each job.
                let asked = ["capability", "query", "source", "sort"]
                    .iter()
                    .any(|k| arg_str(a, k).is_some_and(|v| !v.is_empty()));
                let jobs = (!asked).then(|| by_job(&cards));
                if !asked {
                    cards.retain(|m| fit(m) == 0);
                }
                let page = a.get("page").and_then(Value::as_u64).unwrap_or(1).max(1) as usize;
                let from = (page - 1).saturating_mul(FOUND_AT_ONCE);
                let models: Vec<Value> =
                    cards.iter().skip(from).take(FOUND_AT_ONCE).map(model_card).collect();
                let mut out = json!({ "system": r["system"], "models": models });
                let more = cards.len().saturating_sub(from.saturating_add(FOUND_AT_ONCE));
                if more > 0 {
                    out["more"] = json!(more);
                    out["next"] = json!(format!("page: {} has the next ones; narrower words find it sooner.", page + 1));
                }
                if let Some(jobs) = jobs {
                    out["jobs"] = jobs;
                    out["next"] = json!("Ask again with the capability of one of these jobs, or words (query), for its models.");
                }
                if let Some(names) = r.get("capabilities") {
                    out["capabilities"] = names.clone();
                }
                // What runs here comes first, so the first page tells.
                if let Some(n) = find_note(&models).filter(|_| asked && page == 1) {
                    out["note"] = json!(n);
                }
                if let Some(n) = collection_note(&r["list"]) {
                    out["collection"] = json!(n);
                }
                if let Some(e) = r.get("hfError") {
                    out["hfError"] = e.clone();
                }
                if let Some(n) = r.get("hfMissing") {
                    out["hfMissing"] = n.clone();
                }
                Ok(json_result(&out))
            }
            "install_model" => {
                let id = arg_str(a, "id").unwrap_or_default();
                let mut body = json!({ "actor": self.actor() });
                if let Some(v) = arg_str(a, "version").filter(|v| !v.is_empty()) {
                    body["version"] = json!(v);
                }
                install_answer(
                    c.request("POST", &format!("/api/models/{}/install", enc(&id)), Some(&body))
                        .await,
                )
            }
            "find_objects" => {
                let body = json!({ "item": arg(a, "item"), "query": arg(a, "query"), "atSec": a.get("atSec") });
                match c.request("POST", "/api/vfx/find", Some(&body)).await {
                    Ok(v) => {
                        let mut blocks = vec![ContentBlock::text(compact(&json!({ "objects": v["objects"] })))];
                        if let Some(img) = v["image"].as_str().filter(|s| !s.is_empty()) {
                            blocks.push(ContentBlock::image(img.to_string(), "image/png"));
                        }
                        Ok(ok_result(blocks))
                    }
                    Err(ClientError::Core(e)) if e.status == 409 || e.status == 404 => Ok(fail(refusal(&e))),
                    Err(e) => Err(e),
                }
            }
            "make_mask" | "set_mask" | "subject_on_top" | "replace_background" | "remove_object" | "upscale_clip" => {
                let run = match self.pick_run(a) {
                    Ok(r) => r,
                    Err(m) => return Ok(fail(m)),
                };
                let (path, body) = vfx_request(name, a, &self.actor(), run.as_deref());
                match c.request("POST", path, Some(&body)).await {
                    Ok(v) => Ok(json_result(&short_job(v))),
                    Err(ClientError::Core(e)) if e.status == 409 || e.status == 404 || e.status == 400 => Ok(fail(refusal(&e))),
                    Err(e) => Err(e),
                }
            }
            "make_control_map" | "set_pose" => {
                let run = match self.pick_run(a) {
                    Ok(r) => r,
                    Err(m) => return Ok(fail(m)),
                };
                let (path, mut body) = control_request(name, a, &self.actor(), run.as_deref());
                if name == "set_pose" {
                    // Joints by name, the rest kept: the map's pose now is what the agent's changes go onto.
                    let id = arg_str(a, "asset").unwrap_or_default();
                    let current = match c.request("GET", &format!("/api/controls/{}", enc(&id)), None).await {
                        Ok(v) => v,
                        Err(ClientError::Core(e)) if matches!(e.status, 400 | 404) => return Ok(fail(e.message)),
                        Err(e) => return Err(e),
                    };
                    match agent_pose(&arg(a, "pose"), current.get("pose")) {
                        Ok(p) => body["pose"] = p,
                        Err(m) => return Ok(fail(format!("Invalid: {m}"))),
                    }
                }
                let next = if name == "set_pose" {
                    "then look at it with get_control_map."
                } else if arg_str(a, "kind").as_deref() == Some("reference") {
                    r#"its result's asset is the reference picture: give it to an IP-Adapter in generate's addons ({"id": <IP-Adapter from list_addons>, "image": <that asset>, "strength": 0.6})."#
                } else {
                    "its result's asset is the map: look at it with get_control_map({asset, model}), which also gives the generate entry."
                };
                match c.request("POST", path, Some(&body)).await {
                    Ok(v) => Ok(json_result(&job_answer(&v, next))),
                    // A detector that is not installed: name the recipe and the tool that installs it.
                    Err(ClientError::Core(e)) if e.status == 409 && e.code == "ModelNotInstalled" => {
                        let id = e.item.clone().unwrap_or_default();
                        let hint = format!("install_model {id}");
                        Ok(fail(if e.message.contains(&hint) {
                            e.message
                        } else {
                            format!(
                                "{} The detector is the verified model \"{id}\": install it with install_model ({hint}), then try again.",
                                e.message
                            )
                        }))
                    }
                    Err(ClientError::Core(e)) if matches!(e.status, 400 | 404 | 409) => Ok(fail(e.message)),
                    Err(e) => Err(e),
                }
            }
            "get_control_map" => {
                let id = arg_str(a, "asset").unwrap_or_default();
                match c.request("GET", &format!("/api/controls/{}", enc(&id)), None).await {
                    Ok(v) => {
                        let mut info = json!({
                            "asset": id, "kind": v["kind"], "detector": v["detector"], "settings": v["settings"],
                            "label": v["label"], "of": v["of"], "from": v["from"],
                        });
                        for k in ["detectorName", "licence", "licenceName", "edited"] {
                            if !v[k].is_null() {
                                info[k] = v[k].clone();
                            }
                        }
                        if v["pose"].is_object() {
                            info["pose"] = named_pose(&v["pose"]);
                        }
                        // With a model: the add-on entry to put in generate's addons, as the studio's guide sends it.
                        if let Some(model) = arg_str(a, "model").filter(|m| !m.is_empty()) {
                            let kind = v["kind"].as_str().unwrap_or_default();
                            let path = format!("/api/controls/guides?model={}", enc(&model));
                            match c.request("GET", &path, None).await {
                                Ok(g) => match generate_entry(&g, kind, &id, &model) {
                                    Ok(e) => info["generate"] = e,
                                    Err(why) => {
                                        info["generate"] = Value::Null;
                                        info["why"] = json!(why);
                                    }
                                },
                                // A model OVS does not know: the map still comes, with why there is no entry.
                                Err(ClientError::Core(e)) if matches!(e.status, 400 | 404) => {
                                    info["generate"] = Value::Null;
                                    info["why"] = json!(format!("{} (model is a list_models id.)", e.message));
                                }
                                Err(e) => return Err(e),
                            }
                        }
                        // Compact: a pose is 18 points a person.
                        let mut blocks = vec![ContentBlock::text(info.to_string())];
                        match c.bytes(&format!("/api/controls/{}/image", enc(&id))).await {
                            Ok(png) => blocks.push(ContentBlock::image(
                                base64::engine::general_purpose::STANDARD.encode(png),
                                "image/png",
                            )),
                            Err(ClientError::Core(e)) if matches!(e.status, 404 | 400) => return Ok(fail(e.message)),
                            Err(e) => return Err(e),
                        }
                        Ok(ok_result(blocks))
                    }
                    Err(ClientError::Core(e)) if matches!(e.status, 400 | 404) => Ok(fail(e.message)),
                    Err(e) => Err(e),
                }
            }
            "write_model" => {
                let mut body = json!({
                    "recipe": arg(a, "recipe"), "adapter": arg(a, "adapter"), "example": arg(a, "example"), "actor": self.actor(),
                });
                if let Some(n) = a.get("notes") {
                    body["notes"] = n.clone();
                }
                let r = install_answer(c.request("POST", "/api/models/agent", Some(&body)).await)?;
                Ok(self.wrote_model(c, a, r).await)
            }
            // What a model's makers say about using it: every agent gets it before it first uses the model.
            "set_model_guide" => {
                let id = arg_str(a, "model").unwrap_or_default();
                let body = json!({ "notes": arg(a, "notes") });
                match c.request("PUT", &format!("/api/models/{}/guide", enc(&id)), Some(&body)).await {
                    Ok(v) => {
                        self.note_read(&id);
                        Ok(json_result(&crate::models::saved(&v)))
                    }
                    Err(ClientError::Core(e)) if matches!(e.status, 400 | 404) => Ok(fail(format!("{} (list_models has the ids)", e.message))),
                    Err(e) => Err(e),
                }
            }
            "install_hf_model" => {
                let mut body = json!({ "repo": arg(a, "repo"), "actor": self.actor() });
                if let Some(v) = arg_str(a, "version") {
                    body["version"] = json!(v);
                }
                install_answer(c.request("POST", "/api/models/hf/install", Some(&body)).await)
            }
            // Add-ons for a model family: the cards, an install (the user is asked unless it is a verified, ungated one) and
            // what is on this PC. Importing a file and removing are the user's: no tool for them.
            "find_addons" => {
                let mut path = format!("/api/addons/hf?family={}", enc(&arg_str(a, "family").unwrap_or_default()));
                for k in ["kind", "q"] {
                    if let Some(v) = arg_str(a, k).filter(|s| !s.is_empty()) {
                        path.push_str(&format!("&{k}={}", enc(&v)));
                    }
                }
                match c.request("GET", &path, None).await {
                    // `{cards, hfFailed}`; an older core answered the cards alone.
                    Ok(Value::Array(cards)) => Ok(json_result(&json!({ "cards": cards }))),
                    Ok(found) => Ok(json_result(&json!({
                        "cards": found.get("cards").cloned().unwrap_or_else(|| json!([])),
                        "hfFailed": found.get("hfFailed").cloned().unwrap_or(Value::Bool(false)),
                    }))),
                    Err(ClientError::Core(e)) if matches!(e.status, 404 | 409 | 502) => Ok(fail(e.message)),
                    Err(e) => Err(e),
                }
            }
            "install_addon" => {
                let mut body = json!({ "family": arg(a, "family"), "actor": self.actor() });
                for k in ["repo", "verified", "file"] {
                    if let Some(v) = arg_str(a, k) {
                        body[k] = json!(v);
                    }
                }
                match c.request("POST", "/api/addons/install", Some(&body)).await {
                    Err(ClientError::Core(e)) if e.code == "NeedsApproval" => Ok(json_result(&json!({
                        "waitingForUser": true,
                        "message": format!(
                            "{} Wait for the user to answer in the studio; do not ask again.",
                            e.message
                        ),
                    }))),
                    r => install_answer(r),
                }
            }
            "list_addons" => {
                let all = c.request("GET", "/api/addons", None).await?;
                // The adult stubs the core sends while Settings hides adult add-ons are not for the agent.
                let mut addons: Vec<Value> = all.as_array().cloned().unwrap_or_default();
                addons.retain(|x| x["hidden"] != true);
                if let Some(family) = arg_str(a, "family").filter(|s| !s.is_empty()) {
                    let models = c.request("GET", "/api/models", None).await?;
                    let support = models["models"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|m| m["id"] == family.as_str())
                        .map(|m| m["addons"].clone());
                    let Some(support) = support else {
                        return Ok(fail(format!("There is no model {family}; list_models has the ids.")));
                    };
                    if !support.is_object() {
                        return Ok(fail(format!("{family} takes no add-ons.")));
                    }
                    addons.retain(|x| addon_fits(x, &support));
                }
                Ok(json_result(&json!({ "addons": addons })))
            }
            // The inspection as the core gives it; a gated repository's refusal says where to go, as an install's does.
            "inspect_model" => {
                let repo = arg_str(a, "repo").unwrap_or_default();
                match (arg_str(a, "model").filter(|m| !m.is_empty()), repo.is_empty()) {
                    (Some(id), true) => {
                        return Ok(match self.whole_model(c, &id).await? {
                            Some(m) => json_result(&m),
                            None => fail(format!(
                                "OVS has no model {id}: list_models has the ids. A Hugging Face model is looked at by its \
                                 repo (\"org/name\")."
                            )),
                        });
                    }
                    (None, false) => {}
                    _ => {
                        return Ok(fail(
                            "Give model (an id from list_models) or repo (a Hugging Face \"org/name\"), one of the two.",
                        ));
                    }
                }
                let path = format!("/api/models/hf/inspect?repo={}", enc(&repo));
                install_answer(c.request("GET", &path, None).await)
            }
            "read_model_docs" => Ok(match crate::models::docs(c, a).await? {
                Ok(t) => text(t),
                Err(e) => fail(e),
            }),
            "write_family" => {
                let mut body = json!({
                    "family": arg(a, "family"), "familyPy": arg(a, "familyPy"), "recipe": arg(a, "recipe"), "example": arg(a, "example"),
                    "actor": self.actor(),
                });
                if let Some(n) = a.get("notes") {
                    body["notes"] = n.clone();
                }
                let r = install_answer(c.request("POST", "/api/models/families/agent", Some(&body)).await)?;
                Ok(self.wrote_model(c, a, r).await)
            }
            "get_scene_example" => {
                let path = match a.get("name").and_then(Value::as_str) {
                    Some(n) => format!(
                        "/api/scene-examples/{}",
                        percent_encoding::utf8_percent_encode(n, percent_encoding::NON_ALPHANUMERIC)
                    ),
                    None => "/api/scene-examples".to_string(),
                };
                match c.request("GET", &path, None).await {
                    Ok(v) => Ok(json_result(&v)),
                    Err(ClientError::Core(e)) if e.status == 404 => Ok(fail(e.message)),
                    Err(e) => Err(e),
                }
            }
            "get_guide" => {
                let path = match a.get("topic").and_then(Value::as_str) {
                    Some(t) => format!(
                        "/api/guide/{}",
                        percent_encoding::utf8_percent_encode(t, percent_encoding::NON_ALPHANUMERIC)
                    ),
                    None => "/api/guide".to_string(),
                };
                match c.request("GET", &path, None).await {
                    Ok(v) => Ok(json_result(&v)),
                    Err(ClientError::Core(e)) if e.status == 404 => Ok(fail(e.message)),
                    Err(e) => Err(e),
                }
            }
            "install_scene_package" => {
                let body = json!({ "name": arg(a, "name"), "version": arg(a, "version"), "actor": self.actor() });
                match c.request("POST", "/api/scene-packages", Some(&body)).await {
                    // A library of OVS's own: no job, only how to use it.
                    Ok(v) if v["shipped"] == true => Ok(json_result(&v)),
                    r => install_answer(r),
                }
            }
            "generate" => {
                let run = match self.pick_run(a) {
                    Ok(r) => r,
                    Err(m) => return Ok(fail(m)),
                };
                let look = arg_str(a, "look").filter(|l| !l.is_empty());
                let model = arg_str(a, "model").filter(|m| !m.is_empty());
                if look.is_none() && model.is_none() {
                    return Ok(fail("generate needs a model (list_models), or a look (list_looks), which has its own model."));
                }
                // `false` asks nothing: only `true` needs a look.
                if look.is_none() && a.get("withoutMissing") == Some(&Value::Bool(true)) {
                    return Ok(fail("withoutMissing is only for a generation with a look."));
                }
                let takes = arg_num(a, "takes").filter(|n| *n > 1.0);
                if takes.is_some() && self.in_a_chain() {
                    return Ok(fail(
                        "A run_chain step waits for one job: leave takes out, or call generate with takes outside a chain.",
                    ));
                }
                if takes.is_some() && look.is_some() {
                    return Ok(fail(
                        "takes is not for a look: make one picture, then more of it with make_again({mode: \"more\", count}).",
                    ));
                }
                let uses: Vec<String> = self.generate_model(c, &Value::Object(a.clone())).await.into_iter().collect();
                let no_notes = match self.unread(c, name, &uses).await {
                    Unread::Notes(v) => return Ok(json_result(&v)),
                    Unread::NoneYet(ids) => ids,
                };
                let mut body = json!({ "inputs": arg(a, "inputs"), "actor": self.actor() });
                if let Some(m) = &model {
                    body["model"] = json!(m);
                }
                if let Some(n) = takes {
                    body["takes"] = json!(n as u64);
                }
                if let Some(t) = a.get("wordsOf").filter(|t| !t.is_null()) {
                    if takes.is_some() || look.is_some() {
                        return Ok(fail("wordsOf goes with a speech model alone: leave takes and look out."));
                    }
                    body["wordsOf"] = t.clone();
                }
                if let Some(s) = arg_str(a, "sequence").filter(|s| !s.is_empty()) {
                    body["sequence"] = json!(s);
                }
                if let Some(t) = a.get("typed").filter(|t| !t.is_null()) {
                    if takes.is_some() || look.is_some() {
                        return Ok(fail("typed goes with a speech model alone: leave takes and look out."));
                    }
                    body["typed"] = t.clone();
                }
                if let Some(v) = a.get("clips").filter(|v| !v.is_null()) {
                    if takes.is_some() || look.is_some() {
                        return Ok(fail("clips says where a speech model's captions go: leave takes and look out."));
                    }
                    body["clips"] = v.clone();
                }
                if let Some(r) = run {
                    body["runId"] = json!(r);
                }
                if let Some(x) = a.get("addons").filter(|x| !x.is_null()) {
                    body["addons"] = x.clone();
                }
                if let Some(l) = &look {
                    body["look"] = json!(l);
                    if let Some(x) = a.get("withoutMissing").filter(|x| !x.is_null()) {
                        body["withoutMissing"] = x.clone();
                    }
                }
                match c.request("POST", "/api/generate", Some(&body)).await {
                    Ok(job) if look.is_some() => Ok(json_result(&told(look_generate_answer(&job), &no_notes))),
                    Ok(v) if takes.is_some() => Ok(match several_jobs(&v) {
                        Some(out) => json_result(&told(out, &no_notes)),
                        None => fail("OVS started no job: try again."),
                    }),
                    Ok(job) => Ok(json_result(&told(short_job(job), &no_notes))),
                    Err(ClientError::Core(e)) if look.is_some() && (e.code.starts_with("Look") || e.code == "ModelNotInstalled") => {
                        Ok(fail(look_refusal(&e)))
                    }
                    Err(ClientError::Core(e)) if e.code == "NotInstalled" => Ok(fail(format!(
                        "{} Call install_model with {} first.",
                        e.message,
                        arg(a, "model").as_str().unwrap_or("it")
                    ))),
                    Err(ClientError::Core(e)) if e.code == "Invalid" => Ok(fail(format!(
                        "{}: {} (inspect_model gives the model's inputs)",
                        e.code, e.message
                    ))),
                    Err(e) => Err(e),
                }
            }
            "list_looks" => {
                let all = c.request("GET", "/api/looks", None).await?;
                let looks: Vec<Value> = all.as_array().into_iter().flatten().map(look_entry).collect();
                Ok(json_result(&json!({ "looks": looks })))
            }
            "save_look" => {
                let ingredients = ["model", "addons", "style", "references", "defaults"];
                let has = |k: &str| a.get(k).is_some_and(|x| !x.is_null());
                let from = has("from");
                let ing = ingredients.iter().any(|k| has(k));
                if from == ing {
                    return Ok(fail(if from {
                        "save_look takes from (a generated asset's card) or the ingredients (model, addons, style, references, defaults), not both."
                    } else {
                        "save_look needs from ({asset}: a generated asset) or the ingredients: at least a model."
                    }));
                }
                if ing && !has("model") {
                    return Ok(fail("save_look from ingredients needs a model (list_models); or give from: {asset} to save from a generated asset's card."));
                }
                let mut body = json!({ "actor": self.actor() });
                for k in ["name", "from", "model", "addons", "style", "references", "defaults", "overwrite"] {
                    if let Some(x) = a.get(k).filter(|x| !x.is_null()) {
                        body[k] = x.clone();
                    }
                }
                match c.request("POST", "/api/looks", Some(&body)).await {
                    Ok(l) => Ok(json_result(&json!({
                        "id": l["id"], "name": l["name"], "version": l["version"],
                        "next": format!(
                            "Saved. Use it with generate({{\"look\": \"{}\", \"inputs\": {{...}}}}); it is kept for every project.",
                            l["id"].as_str().unwrap_or_default()
                        ),
                    }))),
                    Err(ClientError::Core(e)) if matches!(e.status, 400 | 404 | 409) => {
                        Ok(fail(look_refusal(&e)))
                    }
                    Err(e) => Err(e),
                }
            }
            "rename_look" => {
                let id = arg_str(a, "look").unwrap_or_default();
                let body = json!({ "name": arg(a, "name"), "actor": self.actor() });
                match c.request("POST", &format!("/api/looks/{}/rename", enc(&id)), Some(&body)).await {
                    Ok(l) => Ok(json_result(&json!({
                        "id": l["id"], "name": l["name"], "version": l["version"],
                        "next": format!(
                            "Renamed: its id stays {}, so generate({{\"look\": \"{}\"}}) and the projects using it are unchanged.",
                            l["id"].as_str().unwrap_or(&id),
                            l["id"].as_str().unwrap_or(&id)
                        ),
                    }))),
                    Err(ClientError::Core(e)) if e.code == "LookExists" => Ok(fail(format!(
                        "{} Ask the user for another name.",
                        e.message
                    ))),
                    Err(ClientError::Core(e)) if matches!(e.status, 400 | 404 | 409) => {
                        Ok(fail(look_refusal(&e)))
                    }
                    Err(e) => Err(e),
                }
            }
            "update_look" => {
                let id = arg_str(a, "look").unwrap_or_default();
                let body = json!({ "actor": self.actor() });
                match c.request("POST", &format!("/api/looks/{}/update", enc(&id)), Some(&body)).await {
                    Ok(l) => {
                        let mut out = look_entry(&l);
                        let mut next = format!(
                            "This project now uses version {} of {id} for new generations; existing assets keep their cards.",
                            l["version"]
                        );
                        if l["familyChanged"] == true {
                            next.push_str(" The model changed since the project started using the look: results may differ; tell the user.");
                        }
                        out["next"] = json!(next);
                        Ok(json_result(&out))
                    }
                    Err(ClientError::Core(e)) if matches!(e.status, 400 | 404 | 409) => {
                        Ok(fail(look_refusal(&e)))
                    }
                    Err(e) => Err(e),
                }
            }
            "run_pipeline" => {
                let run = match self.pick_run(a) {
                    Ok(r) => r,
                    Err(m) => return Ok(fail(m)),
                };
                let uses: Vec<String> = arg(a, "models")
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|m| m.as_str().map(str::to_string))
                    .collect();
                let no_notes = match self.unread(c, name, &uses).await {
                    Unread::Notes(v) => return Ok(json_result(&v)),
                    Unread::NoneYet(ids) => ids,
                };
                let mut body = json!({ "code": arg(a, "code"), "models": arg(a, "models"), "actor": self.actor() });
                for k in ["name", "addons", "inputs"] {
                    if let Some(x) = a.get(k).filter(|x| !x.is_null()) {
                        body[k] = x.clone();
                    }
                }
                if let Some(r) = run {
                    body["runId"] = json!(r);
                }
                match c.request("POST", "/api/pipelines/run", Some(&body)).await {
                    Ok(job) => {
                        let out = job_answer(
                            &job,
                            "its result names the new assets (one per file the code saved, one undoable step): look at \
                             them with get_frame or add_clip. If it failed, its error names the line of your code \
                             (pipeline.py line N): fix it and call run_pipeline again. When the result is right, keep \
                             it with save_technique({\"name\": \"...\", \"from\": {\"asset\": \"<the new asset>\"}}).",
                        );
                        Ok(json_result(&told(out, &no_notes)))
                    }
                    Err(ClientError::Core(e)) if e.code != "Stopped" && matches!(e.status, 400 | 404 | 409) => {
                        Ok(fail(pipeline_refusal(&e)))
                    }
                    Err(e) => Err(e),
                }
            }
            "save_technique" => {
                let has = |k: &str| a.get(k).is_some_and(|x| !x.is_null());
                let from = has("from");
                let ing = ["code", "models", "addons"].iter().any(|k| has(k));
                if from && ing {
                    return Ok(fail(
                        "save_technique takes from (a pipeline result's card) or the code and models, not both.",
                    ));
                }
                if !from && !(has("code") && has("models")) {
                    return Ok(fail(
                        "save_technique needs from ({asset}: a result a pipeline made) or the code with its models \
                         (every model the code runs), and addons and inputs (the form) when it has them.",
                    ));
                }
                let mut body = json!({ "actor": self.actor() });
                for k in [
                    "name",
                    "description",
                    "from",
                    "code",
                    "models",
                    "addons",
                    "inputs",
                    "overwrite",
                ] {
                    if let Some(x) = a.get(k).filter(|x| !x.is_null()) {
                        body[k] = x.clone();
                    }
                }
                match c.request("POST", "/api/techniques", Some(&body)).await {
                    Ok(t) => {
                        let id = t["id"].as_str().unwrap_or_default();
                        Ok(json_result(&json!({
                            "id": id, "name": t["name"], "version": t["version"],
                            "next": format!(
                                "Saved (version {}). Run it with run_technique({{\"technique\": \"{id}\", \"inputs\": {{...}}}}) \
                                 (list_techniques shows its form); it is kept for every project.",
                                t["version"]
                            ),
                        })))
                    }
                    Err(ClientError::Core(e)) if e.code != "Stopped" && matches!(e.status, 400 | 404 | 409) => {
                        Ok(fail(technique_refusal(&e)))
                    }
                    Err(e) => Err(e),
                }
            }
            "list_techniques" => {
                let all = c.request("GET", "/api/techniques", None).await?;
                let all = all.as_array().cloned().unwrap_or_default();
                let Some(given) = arg_str(a, "technique") else {
                    let list: Vec<Value> = all.iter().map(technique_entry).collect();
                    return Ok(json_result(&json!({ "techniques": list })));
                };
                let id = match technique_id(&all, &given) {
                    Ok(id) => id,
                    Err(m) => return Ok(fail(m)),
                };
                let Some(t) = all.iter().find(|t| t["id"] == json!(id)) else {
                    return Ok(fail(format!(
                        "There is no technique {given}: list_techniques lists each one's id and name."
                    )));
                };
                let mut out = technique_entry(t);
                if t["deleted"] != true {
                    let used = t.get("pinned").filter(|p| p.is_object()).unwrap_or(t);
                    let path = format!("/api/techniques/{}/code?version={}", enc(&id), used["version"]);
                    match c.request("GET", &path, None).await {
                        Ok(code) => out["code"] = code["code"].clone(),
                        Err(ClientError::Core(e)) if e.status == 404 => out["code"] = json!(null),
                        Err(e) => return Err(e),
                    }
                }
                Ok(json_result(&json!({ "techniques": [out] })))
            }
            "run_technique" => {
                let run = match self.pick_run(a) {
                    Ok(r) => r,
                    Err(m) => return Ok(fail(m)),
                };
                let id = match self.technique_arg(c, a).await? {
                    Ok(id) => id,
                    Err(m) => return Ok(fail(m)),
                };
                let mut body = json!({ "actor": self.actor() });
                for k in ["inputs", "withoutMissing"] {
                    if let Some(x) = a.get(k).filter(|x| !x.is_null()) {
                        body[k] = x.clone();
                    }
                }
                if let Some(r) = run {
                    body["runId"] = json!(r);
                }
                let path = format!("/api/techniques/{}/run", enc(&id));
                match c.request("POST", &path, Some(&body)).await {
                    Ok(job) => {
                        let t = &job["technique"];
                        let mut out = job_answer(
                            &job,
                            "its result names the new assets (one undoable step): look at them with get_frame or \
                             add_clip.",
                        );
                        if t["pins"] == true {
                            let next = out["next"].as_str().unwrap_or_default().to_string();
                            out["next"] = json!(format!(
                                "{next} This first run pins version {} of {id} for this project: later runs use it.",
                                t["version"]
                            ));
                        }
                        out["technique"] = t.clone();
                        let tell = technique_tell(t);
                        if !tell.is_empty() {
                            out["tell"] = json!(tell);
                        }
                        Ok(json_result(&out))
                    }
                    Err(ClientError::Core(e)) if e.code == "TechniqueNeedsModels" => {
                        Ok(fail(self.needs_models(c, &id, &e).await))
                    }
                    Err(ClientError::Core(e)) if e.code != "Stopped" && matches!(e.status, 400 | 404 | 409) => {
                        Ok(fail(technique_refusal(&e)))
                    }
                    Err(e) => Err(e),
                }
            }
            "update_technique" => {
                let id = match self.technique_arg(c, a).await? {
                    Ok(id) => id,
                    Err(m) => return Ok(fail(m)),
                };
                let body = json!({ "actor": self.actor() });
                let path = format!("/api/techniques/{}/update", enc(&id));
                match c.request("POST", &path, Some(&body)).await {
                    Ok(t) => {
                        let mut out = technique_entry(&t);
                        // The entry's own next (what the new version still needs, a model's code changed) follows.
                        let mut next = format!(
                            "This project now uses version {} of {id} for new runs; existing assets keep their cards.",
                            t["version"]
                        );
                        if let Some(more) = out["next"].as_str() {
                            next = format!("{next} {more}");
                        }
                        out["next"] = json!(next);
                        Ok(json_result(&out))
                    }
                    Err(ClientError::Core(e)) if e.code != "Stopped" && matches!(e.status, 400 | 404 | 409) => {
                        Ok(fail(technique_refusal(&e)))
                    }
                    Err(e) => Err(e),
                }
            }
            "rename_technique" => {
                let id = match self.technique_arg(c, a).await? {
                    Ok(id) => id,
                    Err(m) => return Ok(fail(m)),
                };
                let body = json!({ "name": arg(a, "name"), "actor": self.actor() });
                let path = format!("/api/techniques/{}/rename", enc(&id));
                match c.request("POST", &path, Some(&body)).await {
                    Ok(t) => {
                        let id = t["id"].as_str().unwrap_or(&id).to_string();
                        Ok(json_result(&json!({
                            "id": id, "name": t["name"], "version": t["version"],
                            "next": format!(
                                "Renamed: its id stays {id}, so run_technique({{\"technique\": \"{id}\"}}) and the \
                                 projects using it are unchanged."
                            ),
                        })))
                    }
                    Err(ClientError::Core(e)) if e.code == "TechniqueExists" => {
                        Ok(fail(format!("{} Ask the user for another name.", e.message)))
                    }
                    Err(ClientError::Core(e)) if e.code != "Stopped" && matches!(e.status, 400 | 404 | 409) => {
                        Ok(fail(technique_refusal(&e)))
                    }
                    Err(e) => Err(e),
                }
            }
            "list_styles" => {
                let listed = c.request("GET", "/api/styles", None).await?;
                let Some(given) = arg_str(a, "style") else {
                    let mut out =
                        json!({ "styles": listed["styles"], "pin": listed["pin"] });
                    if let Some(next) = pin_next(&listed) {
                        out["next"] = json!(next);
                    }
                    return Ok(json_result(&out));
                };
                self.style_in_full(c, &listed, &given, arg_num(a, "version"))
                    .await
            }
            "create_style" | "edit_style" | "save_style_as" => {
                // The list names a style by its id: the one edited or copied, and another style's picture.
                let other_pictures = a
                    .get("refs")
                    .and_then(Value::as_array)
                    .is_some_and(|r| r.iter().any(|x| x.get("styleRef").is_some()));
                let listed = if name != "create_style" || other_pictures {
                    self.styles_listed(c).await?
                } else {
                    json!({})
                };
                let mut body = json!({ "actor": self.actor() });
                let keys: &[&str] = match name {
                    "create_style" => &["name"],
                    "save_style_as" => &["name", "version"],
                    _ => &[],
                };
                for k in keys.iter().chain(&[
                    "description",
                    "doc",
                    "words",
                    "data",
                    "refs",
                    "needs",
                    "change",
                ]) {
                    if let Some(x) = a.get(*k).filter(|x| !x.is_null()) {
                        body[*k] = x.clone();
                    }
                }
                // Another style's picture is named by its id, whichever the agent gave.
                if let Some(refs) = body.get_mut("refs").and_then(Value::as_array_mut) {
                    for r in refs {
                        if let Some(s) = r.pointer_mut("/styleRef/style")
                            && let Some(given) = s.as_str().map(str::to_string)
                        {
                            *s = json!(style_id(&listed, &given));
                        }
                    }
                }
                if a.get("fromProject") == Some(&json!(true)) {
                    let p = c.request("GET", "/api/project", None).await?;
                    body["from"] = json!({
                        "project": { "name": p["project"]["name"], "dir": p["dir"] }
                    });
                }
                let path = match name {
                    "create_style" => "/api/styles".to_string(),
                    _ => {
                        let id = style_id(&listed, &arg_str(a, "style").unwrap_or_default());
                        let verb = if name == "edit_style" { "edit" } else { "copy" };
                        format!("/api/styles/{}/{verb}", enc(&id))
                    }
                };
                match c.request("POST", &path, Some(&body)).await {
                    Ok(s) => {
                        let id = s["id"].as_str().unwrap_or_default();
                        let use_it = format!(
                            "use_style({{\"style\": \"{id}\"}}) makes this project use it (ask the user)."
                        );
                        let next = match name {
                            "edit_style" => format!(
                                "Saved as version {}; the earlier versions stay. A project using an earlier \
                                 version keeps it until use_style({{\"style\": \"{id}\"}}) moves it (offer it to \
                                 the user).",
                                s["version"]
                            ),
                            "save_style_as" => format!(
                                "Saved as a new style, kept for every project; the one it came from is unchanged. \
                                 {use_it}"
                            ),
                            _ => format!(
                                "Saved (version {}), kept for every project. This project does not use it until \
                                 {use_it}",
                                s["version"]
                            ),
                        };
                        let mut out = json!({
                            "id": id, "name": s["name"], "version": s["version"], "next": next,
                        });
                        if name == "edit_style" {
                            out["change"] = s["change"].clone();
                        }
                        Ok(json_result(&out))
                    }
                    Err(ClientError::Core(e)) if STYLE_REFUSALS.contains(&e.code.as_str()) => {
                        Ok(fail(style_refusal(&e, name)))
                    }
                    Err(e) => Err(e),
                }
            }
            "use_style" => {
                let version = a.get("version").filter(|v| !v.is_null());
                let (path, body) = match a.get("style") {
                    Some(Value::Null) if version.is_some() => {
                        return Ok(fail(
                            "A version goes with a style: give style, or leave version out to stop using one.",
                        ));
                    }
                    Some(Value::Null) => (
                        "/api/styles/stop-using".to_string(),
                        json!({ "actor": self.actor() }),
                    ),
                    Some(Value::String(given)) => {
                        let listed = self.styles_listed(c).await?;
                        let id = style_id(&listed, given);
                        let mut body = json!({ "actor": self.actor() });
                        if let Some(v) = version {
                            body["version"] = v.clone();
                        }
                        (format!("/api/styles/{}/use", enc(&id)), body)
                    }
                    _ => {
                        return Ok(fail(
                            "MCP error -32602: Input validation error: Invalid arguments for tool use_style: \
                             Expected string or null at style",
                        ));
                    }
                };
                match c.request("POST", &path, Some(&body)).await {
                    Ok(r) => {
                        let pin = &r["pin"];
                        let next = match pin["id"].as_str() {
                            Some(id) => format!(
                                "This project now uses the style {}, version {}. Read it with \
                                 list_styles({{\"style\": \"{id}\"}}) and follow it: nothing is added to prompts \
                                 by itself, so write its words into yours.",
                                pin["name"].as_str().unwrap_or(id),
                                pin["version"]
                            ),
                            None => "This project uses no style now.".to_string(),
                        };
                        Ok(json_result(&json!({ "pin": pin, "next": next })))
                    }
                    Err(ClientError::Core(e)) if STYLE_REFUSALS.contains(&e.code.as_str()) => {
                        Ok(fail(style_refusal(&e, name)))
                    }
                    Err(e) => Err(e),
                }
            }
            "rename_style" | "export_style" => {
                let listed = self.styles_listed(c).await?;
                let id = style_id(&listed, &arg_str(a, "style").unwrap_or_default());
                let mut body = json!({ "actor": self.actor() });
                let keys: &[&str] = if name == "rename_style" {
                    &["name"]
                } else {
                    &["path", "version"]
                };
                for k in keys {
                    if let Some(x) = a.get(*k).filter(|x| !x.is_null()) {
                        body[*k] = x.clone();
                    }
                }
                let verb = if name == "rename_style" {
                    "rename"
                } else {
                    "export"
                };
                let path = format!("/api/styles/{}/{verb}", enc(&id));
                match c.request("POST", &path, Some(&body)).await {
                    Ok(r) if name == "export_style" => Ok(json_result(&json!({
                        "path": r["path"],
                        "next": "Written. Share this file; import_style brings the style in on another PC.",
                    }))),
                    Ok(s) => {
                        let id = s["id"].as_str().unwrap_or(&id).to_string();
                        Ok(json_result(&json!({
                            "id": id, "name": s["name"], "version": s["version"],
                            "next": format!(
                                "Renamed: its id stays {id}, so the projects using it are unchanged."
                            ),
                        })))
                    }
                    Err(ClientError::Core(e)) if STYLE_REFUSALS.contains(&e.code.as_str()) => {
                        Ok(fail(style_refusal(&e, name)))
                    }
                    Err(e) => Err(e),
                }
            }
            "import_style" => {
                let mut body = json!({ "actor": self.actor() });
                for k in ["path", "name"] {
                    if let Some(x) = a.get(k).filter(|x| !x.is_null()) {
                        body[k] = x.clone();
                    }
                }
                match c.request("POST", "/api/styles/import", Some(&body)).await {
                    Ok(s) => {
                        let id = s["id"].as_str().unwrap_or_default();
                        Ok(json_result(&json!({
                            "id": id, "name": s["name"], "version": s["version"],
                            "next": format!(
                                "Imported as a new style, kept for every project. Read it with \
                                 list_styles({{\"style\": \"{id}\"}}); use_style({{\"style\": \"{id}\"}}) makes \
                                 this project use it (ask the user)."
                            ),
                        })))
                    }
                    Err(ClientError::Core(e)) if STYLE_REFUSALS.contains(&e.code.as_str()) => {
                        Ok(fail(style_refusal(&e, name)))
                    }
                    Err(e) => Err(e),
                }
            }
            "get_style_sources" => Ok(json_result(
                &c.request("GET", "/api/styles/sources", None).await?,
            )),
            "get_recipe" => {
                let id = arg_str(a, "asset").unwrap_or_default();
                let p = self.project(c).await?;
                let Some(asset) = p["assets"].get(&id).filter(|x| x.is_object()) else {
                    return Ok(fail(format!("Asset {id} not found: see list_assets.")));
                };
                let meta = &asset["meta"];
                match meta.get("recipe").filter(|r| r.is_object()) {
                    Some(recipe) => Ok(json_result(&json!({ "recipe": recipe, "made": meta["made"] }))),
                    None if meta.get("made").is_some_and(Value::is_object) => Ok(fail(format!(
                        "{id} was generated before OVS kept recipe cards, so it has no recipe and cannot be made again; \
                         its meta.made (list_assets) says what it was asked. Make a new one with generate."
                    ))),
                    None => Ok(fail(format!(
                        "{id} has no recipe card: only a picture or video OVS generated has one, so it cannot be made \
                         again. Make a new one with generate."
                    ))),
                }
            }
            "make_again" => {
                let run = match self.pick_run(a) {
                    Ok(r) => r,
                    Err(m) => return Ok(fail(m)),
                };
                if self.pinned.is_some() && arg_num(a, "count").is_some_and(|n| n > 1.0) {
                    return Ok(fail(
                        "A run_chain step waits for one job: use count 1 per step, or call make_again with a higher count outside a chain.",
                    ));
                }
                let mut body = json!({ "asset": arg(a, "asset"), "mode": arg(a, "mode"), "actor": self.actor() });
                for k in ["count", "inputs", "allowNotExact"] {
                    if let Some(x) = a.get(k).filter(|x| !x.is_null()) {
                        body[k] = x.clone();
                    }
                }
                if let Some(r) = run {
                    body["runId"] = json!(r);
                }
                match c.request("POST", "/api/recipes/again", Some(&body)).await {
                    Ok(v) => Ok(match again_answer(&v) {
                        Some(out) => json_result(&out),
                        None => fail("OVS started no job for make_again: try again, or make a new one with generate."),
                    }),
                    Err(ClientError::Core(e)) if matches!(e.status, 400 | 404 | 409) => {
                        Ok(fail(again_refusal(&e)))
                    }
                    Err(e) => Err(e),
                }
            }
            "apply_ops" => {
                let ops = arg(a, "ops").as_array().cloned().unwrap_or_default();
                let rate = ops.iter().any(|o| o["op"] == "setProject");
                let r = self.apply(c, a, ops).await;
                if rate {
                    *self.fps.lock().unwrap() = None;
                }
                r
            }
            "render" => {
                let mut body = json!({"outFile": arg(a, "outFile"), "actor": self.actor()});
                // Render options (spec 2026-12-12-render-dialog), passed on as given.
                for k in [
                    "preset",
                    "size",
                    "quality",
                    "format",
                    "alpha",
                    "subtitles",
                ] {
                    if let Some(v) = a.get(k).filter(|v| !v.is_null()) {
                        body[k] = v.clone();
                    }
                }
                // Only a part of the video, whose times go into the file's name.
                let (from, to) = (arg_num(a, "startSec"), arg_num(a, "endSec"));
                if from.is_some() || to.is_some() {
                    let fps = fps_of(&self.project(c).await?);
                    body["range"] = json!({"in": frames(from.unwrap_or(0.0), fps)});
                    if let Some(s) = to {
                        body["range"]["out"] = json!(frames(s, fps));
                    }
                    body["namePart"] = json!(true);
                }
                let mut notes_path = "/api/render/licences".to_string();
                if let Some(s) = arg_str(a, "sequence").filter(|s| !s.is_empty()) {
                    notes_path = format!("{notes_path}?sequence={}", enc(&s));
                    body["sequence"] = Value::String(s);
                }
                let mut job = c.request("POST", "/api/render", Some(&body)).await?;
                // The licences of what made the video's generated media: a note, never a block (Decision 16).
                if let Ok(notes) = c.request("GET", &notes_path, None).await
                    && let Some(o) = job.as_object_mut()
                {
                    o.insert("licences".into(), notes);
                }
                // A sound has no picture, and a transparent one is not black.
                let sound = ["wav", "m4a"].iter().any(|f| body["format"] == *f);
                if !sound && body["alpha"] != json!(true) {
                    let part = (from.unwrap_or(0.0), to.unwrap_or(f64::INFINITY));
                    let seq = body["sequence"].as_str().map(str::to_string);
                    if let Some(b) = self.black_gaps(c, seq, part).await {
                        job["black"] = b;
                    }
                }
                Ok(json_result(&job))
            }
            "export_queue" => self.export_queue(c, a).await,
            "get_status" => Ok(json_result(&c.request("GET", "/api/status", None).await?)),
            "run_chain" => {
                let steps = arg(a, "steps");
                let uses = self.chain_models(c, &steps).await;
                let no_notes = match self.unread(c, name, &uses).await {
                    Unread::Notes(v) => return Ok(json_result(&v)),
                    Unread::NoneYet(ids) => ids,
                };
                let body = json!({
                    "label": arg(a, "label"), "steps": steps, "actor": self.actor(), "side": self.side,
                    "seen": self.seen(), "timeline": self.work_timeline(c, a).await?,
                });
                let mut r = c.request("POST", "/api/chains", Some(&body)).await?;
                let wait = arg_num(a, "waitSec").unwrap_or(0.0).clamp(0.0, 300.0);
                let Some(id) = r["job"]["id"].as_str().filter(|_| wait > 0.0) else {
                    r["job"] = short_job(r["job"].take());
                    return Ok(json_result(&told(r, &no_notes)));
                };
                let path = format!("/api/jobs/{}", enc(id));
                let until = Instant::now() + Duration::from_secs_f64(wait);
                loop {
                    let j = c.request("GET", &path, None).await?;
                    let done = matches!(j["state"].as_str(), Some("done" | "failed" | "cancelled"));
                    if done || Instant::now() >= until {
                        let out = json!({ "job": short_job(j), "runId": r["runId"] });
                        return Ok(json_result(&told(out, &no_notes)));
                    }
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }
            "get_job" => {
                let ids = a.get("ids").and_then(Value::as_array);
                let ask: Vec<String> = match (ids, arg_str(a, "id")) {
                    (Some(l), None) => l.iter().filter_map(|i| i.as_str().map(str::to_string)).collect(),
                    (None, Some(id)) => vec![id],
                    _ => return Ok(fail("Give id (one job) or ids (several jobs), one of the two.")),
                };
                // waitSec: answer when the jobs end (or the wait is up), not after every poll.
                let wait = Duration::from_secs_f64(arg_num(a, "waitSec").unwrap_or(0.0).clamp(0.0, 300.0));
                let whole = arg_str(a, "log").as_deref() == Some("all");
                let short = |j: Value| if whole { j } else { short_job(j) };
                let mut jobs: Vec<Value> =
                    crate::models::jobs(c, &ask, wait).await?.into_iter().map(short).collect();
                Ok(json_result(&match ids {
                    Some(_) => json!({ "jobs": jobs }),
                    None => jobs.remove(0),
                }))
            }
            "cancel_job" => {
                let path = format!("/api/jobs/{}/cancel-own", enc(&arg_str(a, "id").unwrap_or_default()));
                let mut j = short_job(c.request("POST", &path, Some(&json!({}))).await?);
                j["note"] = json!(match j["state"].as_str() {
                    Some("cancelled") => "Cancelled. Nothing it was making is left in the project.",
                    Some("done") => "It had finished already: its result is in the project.",
                    Some("failed") => "It had failed already.",
                    _ => "It is being stopped, which can take a moment: get_job says when it has ended.",
                });
                Ok(json_result(&j))
            }
            "export_otio" => {
                let mut body = json!({"path": arg(a, "path"), "actor": self.actor()});
                if let Some(s) = arg_str(a, "sequence").filter(|s| !s.is_empty()) {
                    body["sequence"] = Value::String(s);
                }
                let job = c.request("POST", "/api/export-otio", Some(&body)).await?;
                let id = job["id"].as_str().unwrap_or_default().to_string();
                loop {
                    let j = c
                        .request("GET", &format!("/api/jobs/{}", enc(&id)), None)
                        .await?;
                    match j["state"].as_str() {
                        Some("done") => return Ok(json_result(&json!({"path": j["result"]}))),
                        Some(s @ ("failed" | "cancelled")) => {
                            let err = j["error"].as_str().filter(|e| !e.is_empty());
                            return Ok(fail(match err {
                                Some(e) => format!("export {s}: {e}"),
                                None => format!("export {s}"),
                            }));
                        }
                        _ => tokio::time::sleep(Duration::from_millis(250)).await,
                    }
                }
            }
            "list_recording_sources" => Ok(json_result(
                &c.request("GET", "/api/recorder/sources", None).await?,
            )),
            "start_recording" => {
                let voice = arg_num(a, "voiceAtSec");
                let mut sources = Map::new();
                for k in ["screen", "systemSound", "webcam", "mic"] {
                    if let Some(v) = a.get(k) {
                        sources.insert(k.into(), v.clone());
                    }
                }
                let mut body = Map::new();
                if let Some(sec) = voice {
                    // The microphone alone: nothing else is recorded unless it was asked for (the core then refuses it).
                    sources.entry("screen").or_insert_with(|| json!("none"));
                    sources.entry("mic").or_insert_with(|| json!("default"));
                    let (fps, _) = self.fps_info(c).await?;
                    body.insert("voice".into(), json!({ "at": frames(sec, fps) }));
                }
                if !sources.is_empty() {
                    body.insert("sources".into(), Value::Object(sources));
                }
                for k in ["note", "timeline", "sequence"] {
                    if let Some(v) = a.get(k) {
                        body.insert(k.into(), v.clone());
                    }
                }
                body.insert("actor".into(), self.actor());
                let r = c
                    .request("POST", "/api/recordings", Some(&Value::Object(body)))
                    .await?;
                let rec = &r["recording"];
                let waiting = rec["phase"] == "asking" || r["waitingForUser"] == true;
                let message = if waiting {
                    "OVS asked the user to allow this recording. Tell them what you will record and why, then wait: get_recording says when they answered and when it runs. Never stop it before the user says they are done."
                } else if voice.is_some() {
                    "The timeline plays after a 3-second countdown and the user speaks along. Tell them, and never stop it before they say they are done."
                } else {
                    "Recording starts after a 3-second countdown. Tell the user, and never stop it before they say they are done."
                };
                Ok(json_result(
                    &json!({"waitingForUser": waiting, "recording": rec["id"], "message": message}),
                ))
            }
            "get_recording" => match arg_str(a, "id") {
                Some(id) => {
                    let mut v = c
                        .request("GET", &format!("/api/recordings/{}", enc(&id)), None)
                        .await?;
                    add_elapsed_sec(&mut v);
                    Ok(json_result(&v))
                }
                None => {
                    let mut v = c.request("GET", "/api/recordings/current", None).await?;
                    if v["recording"].is_object() {
                        add_elapsed_sec(&mut v["recording"]);
                    }
                    Ok(json_result(&v))
                }
            },
            "stop_recording" => {
                let id = match arg_str(a, "id") {
                    Some(id) => id,
                    None => {
                        let cur = c.request("GET", "/api/recordings/current", None).await?;
                        match cur["recording"]["id"].as_str() {
                            Some(id) => id.to_string(),
                            None => return Ok(fail("No recording is running.")),
                        }
                    }
                };
                let path = format!("/api/recordings/{}", enc(&id));
                // The user may have stopped it already: then only wait for the result.
                let first = c.request("GET", &path, None).await?;
                let over = |v: &Value| {
                    matches!(
                        v["phase"].as_str(),
                        Some("saving" | "done" | "failed" | "refused")
                    )
                };
                if !over(&first) {
                    match c.request("POST", &format!("{path}/stop"), None).await {
                        Ok(_) => {}
                        // It ended between the look and the stop: go on to the result.
                        Err(ClientError::Core(e)) if e.status == 409 => {}
                        Err(e) => return Err(e),
                    }
                }
                let until = Instant::now() + RECORDING_SAVE_WAIT;
                let mut v = first;
                loop {
                    if matches!(v["phase"].as_str(), Some("done" | "failed" | "refused")) {
                        add_elapsed_sec(&mut v);
                        return Ok(json_result(&v));
                    }
                    if Instant::now() >= until {
                        add_elapsed_sec(&mut v);
                        v["timedOut"] = json!(true);
                        v["message"] = json!("Still saving; call get_recording later.");
                        return Ok(json_result(&v));
                    }
                    tokio::time::sleep(RECORDING_POLL).await;
                    v = c.request("GET", &path, None).await?;
                }
            }
            other => Ok(fail(format!("MCP error -32602: Tool {other} not found"))),
        }
    }

    /// `GET /api/styles`, to name a style by its id ([`style_id`]); when it cannot be read, nothing (a name then goes
    /// on as an id).
    async fn styles_listed<C: Core>(&self, c: &C) -> Result<Value, ClientError> {
        match c.request("GET", "/api/styles", None).await {
            Ok(v) => Ok(v),
            Err(ClientError::Core(_)) => Ok(json!({})),
            Err(e) => Err(e),
        }
    }

    /// `list_styles` with a style: the version this project uses (when it uses this style and no `version` is
    /// given), else the newest, or `version`; what this PC lacks of its needs; then each reference picture at most
    /// [`STYLE_PICTURE_PX`] on its long side (made by the core), after a line naming it. A picture that cannot be
    /// made is said in words.
    async fn style_in_full<C: Core>(
        &self,
        c: &C,
        listed: &Value,
        given: &str,
        version: Option<f64>,
    ) -> Result<CallToolResult, ClientError> {
        let id = style_id(listed, given);
        let pin = listed.get("pin").filter(|p| p["id"] == json!(id));
        let version = version
            .map(|v| v as i64)
            .or_else(|| pin.and_then(|p| p["version"].as_i64()));
        let path = match version {
            Some(v) => format!("/api/styles/{}?version={v}", enc(&id)),
            None => format!("/api/styles/{}", enc(&id)),
        };
        let mut s = match c.request("GET", &path, None).await {
            Ok(s) => s,
            Err(ClientError::Core(e)) if STYLE_REFUSALS.contains(&e.code.as_str()) => {
                return Ok(fail(style_refusal(&e, "list_styles")));
            }
            Err(e) => return Err(e),
        };
        let refs = s["refs"].as_array().cloned().unwrap_or_default();
        if let Some(list) = s["refs"].as_array_mut() {
            for r in list.iter_mut().filter_map(Value::as_object_mut) {
                r.remove("sha256");
            }
        }
        let mut next = Vec::new();
        if let Some(p) = pin {
            let newest = listed["styles"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|x| x["id"] == json!(id))
                .map(|x| x["version"].clone())
                .unwrap_or(Value::Null);
            next.push(format!(
                "This project uses version {} of this style (the newest is {newest}): follow that version.",
                p["version"]
            ));
        }
        if let Some(lacks) = style_lacks(&s["have"]) {
            next.push(lacks);
        }
        if !refs.is_empty() {
            next.push(format!(
                "Its {} reference pictures follow, each after a line naming it (refs[i]); match the cast and the \
                 look to them.",
                refs.len()
            ));
        }
        if !next.is_empty() {
            s["next"] = json!(next.join(" "));
        }
        let mut blocks = vec![ContentBlock::text(compact(&s))];
        for (i, r) in refs.iter().enumerate() {
            let file = r["file"].as_str().unwrap_or_default();
            let kind = r["kind"].as_str().unwrap_or("other");
            let named = match r["label"].as_str().filter(|l| !l.is_empty()) {
                Some(l) => format!("refs[{i}] ({kind}: {l}), {file}"),
                None => format!("refs[{i}] ({kind}), {file}"),
            };
            let at = format!(
                "/api/styles/{}/ref/{}?max={STYLE_PICTURE_PX}",
                enc(&id),
                enc(file)
            );
            match c.bytes(&at).await {
                Ok(png) => {
                    blocks.push(ContentBlock::text(named));
                    blocks.push(ContentBlock::image(
                        base64::engine::general_purpose::STANDARD.encode(png),
                        "image/png",
                    ));
                }
                Err(ClientError::Core(e)) => blocks.push(ContentBlock::text(format!(
                    "{named} could not be shown: {}",
                    e.message
                ))),
                Err(e) => return Err(e),
            }
        }
        Ok(ok_result(blocks))
    }

    /// The `technique` argument as an id ([`technique_id`]); the list is read first (when it cannot be read, the
    /// argument goes on as an id).
    async fn technique_arg<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<Result<String, String>, ClientError> {
        let given = arg_str(a, "technique").unwrap_or_default();
        let listed = match c.request("GET", "/api/techniques", None).await {
            Ok(v) => v.as_array().cloned().unwrap_or_default(),
            Err(ClientError::Core(_)) => vec![],
            Err(e) => return Err(e),
        };
        Ok(technique_id(&listed, &given))
    }

    /// `TechniqueNeedsModels` for the agent: the core's message, each install (read from the list, which has the
    /// same `missing` for the version this project runs) and when `withoutMissing` helps.
    async fn needs_models<C: Core>(&self, c: &C, id: &str, e: &CoreError) -> String {
        let listed = c.request("GET", "/api/techniques", None).await.ok();
        let entry = listed
            .as_ref()
            .and_then(Value::as_array)
            .and_then(|all| all.iter().find(|t| t["id"] == json!(id)))
            .map(technique_entry);
        let mut out = e.message.clone();
        if let Some(t) = &entry {
            let installs = install_hints(&t["missing"]);
            if !installs.is_empty() {
                out.push_str(&format!(" Install: {}.", installs.join("; ")));
            }
        }
        let only_addons = entry.as_ref().is_some_and(|t| {
            t["missing"]
                .as_array()
                .is_some_and(|m| !m.is_empty() && m.iter().all(|x| x["kind"] == "addon"))
        });
        out.push_str(if only_addons {
            " Or, once the user agreed, call run_technique again with withoutMissing: true to run without those \
             add-ons (the result then differs from the technique's own)."
        } else {
            " A missing model must be installed; withoutMissing: true leaves out only missing add-ons, once the user \
             agreed."
        });
        out
    }

    async fn pending_edits<C: Core>(&self, c: &C) -> Result<CallToolResult, ClientError> {
        let r = c.request("GET", "/api/comments", None).await?;
        let mut open: Vec<Value> = r["comments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|x| x["status"] == "pending" || x["status"] == "sent")
            .cloned()
            .collect();
        if !open.is_empty() {
            let (fps, _) = self.fps_info(c).await?;
            open.iter_mut().for_each(|cm| at_sec(cm, fps));
        }
        let mut content = vec![ContentBlock::text(compact(&Value::Array(open.clone())))];
        if r["stopped"].is_object() {
            content.insert(0, ContentBlock::text(STOPPED_TEXT));
        }
        // R37: prefer the frame captured when the user commented (what they saw); render one only when there is none.
        let shot = |cm: &Value| {
            let c = c.clone();
            let id = cm["id"].as_str().unwrap_or_default().to_string();
            let seq = cm["sequence"].as_str().unwrap_or_default().to_string();
            let at = cm["at"].as_f64().unwrap_or(0.0) as i64;
            let has_shot = cm["screenshot"].as_str().is_some_and(|s| !s.is_empty());
            async move {
                if has_shot {
                    match c
                        .bytes(&format!("/api/comments/{}/screenshot", enc(&id)))
                        .await
                    {
                        Ok(b) => Ok(b),
                        Err(_) => c.frame(Some(&seq), at, Some(640)).await,
                    }
                } else {
                    c.frame(Some(&seq), at, Some(640)).await
                }
            }
        };
        let frames = futures::future::join_all(open.iter().map(shot)).await;
        for (cm, f) in open.iter().zip(frames) {
            let id = cm["id"].as_str().unwrap_or_default();
            match f {
                Ok(png) => {
                    content.push(ContentBlock::text(format!("comment {id}")));
                    content.push(ContentBlock::image(
                        base64::engine::general_purpose::STANDARD.encode(png),
                        "image/png",
                    ));
                }
                Err(e) => content.push(ContentBlock::text(format!(
                    "comment {id}: frame unavailable ({e})"
                ))),
            }
        }
        Ok(ok_result(content))
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// set_keys builds its patch only for the properties its schema offers: the allow-list and the enum agree, and the
    /// page-effect pattern is the one `effect_property` reads.
    #[test]
    fn keyable_properties_match_the_set_keys_schema() {
        let property = &schema_of("set_keys").unwrap()["properties"]["property"];
        let listed: Vec<&str> = property["anyOf"][0]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(listed, KEYABLE);
        assert_eq!(
            property["anyOf"][1]["pattern"],
            r"^effects\.[^.]+\.[A-Za-z_][A-Za-z0-9_]{0,39}$"
        );
        assert_eq!(
            effect_property("effects.fx1.amount"),
            Some(("fx1", "amount"))
        );
        for bad in [
            "effects.fx1",
            "effects..amount",
            "effects.fx1.",
            "effects.fx1.a.b",
            "effects.fx1.9a",
            "effect.fx1.amount",
            "transform.x",
        ] {
            assert_eq!(effect_property(bad), None, "{bad}");
        }
    }

    /// An argument that is missing reads as `null` (never a panic), one that is given as itself.
    #[test]
    fn a_missing_argument_is_null() {
        let a = json!({"name": "lottie-web", "version": null, "n": 2});
        let a = a.as_object().unwrap();
        assert_eq!(arg(a, "track"), Value::Null);
        assert_eq!(arg(a, "version"), Value::Null);
        assert_eq!(arg(a, "name"), json!("lottie-web"));
        assert_eq!(arg(a, "n"), json!(2));
    }

    /// Found testing as a new user: asked for music, find_models listed 12 Hugging Face music models, none runnable,
    /// with nothing saying OVS cannot make audio at all.
    #[test]
    fn find_models_says_so_when_nothing_found_can_run() {
        let unsupported = json!({"status": "unsupportedModel"});
        let note = find_note(&[unsupported.clone(), unsupported.clone()]).expect("a note");
        assert!(note.contains("None of these can run in OVS yet"), "{note}");
        assert!(note.contains("music"), "{note}");
        assert!(note.contains("audio file"), "{note}");
        assert!(find_note(&[]).is_some());
        for ok in ["ready", "installable", "slow"] {
            assert_eq!(
                find_note(&[unsupported.clone(), json!({"status": ok})]),
                None,
                "{ok}"
            );
        }
    }

    use crate::CoreError;

    fn text_of(r: &CallToolResult) -> String {
        r.content
            .iter()
            .filter_map(|c| c.as_text().map(|t| t.text.clone()))
            .collect()
    }

    fn core_err(status: u16, code: &str, message: &str) -> ClientError {
        ClientError::Core(CoreError {
            status,
            code: code.into(),
            message: message.into(),
            item: None,
            link: None,
        })
    }

    #[test]
    fn control_tools_send_the_agent_and_run() {
        let actor = json!({"kind": "agent", "name": "claude"});
        let a =
            json!({"from": {"asset": "a1"}, "kind": "pose", "detector": "dwpose", "runId": "r9"});
        let (path, body) = control_request(
            "make_control_map",
            a.as_object().unwrap(),
            &actor,
            Some("r1"),
        );
        assert_eq!(path, "/api/controls/make");
        assert_eq!(
            body,
            json!({"from": {"asset": "a1"}, "kind": "pose", "detector": "dwpose", "actor": actor, "runId": "r1"})
        );
        let a = json!({"asset": "m1", "pose": {"width": 8, "height": 8, "people": []}});
        let (path, body) = control_request("set_pose", a.as_object().unwrap(), &actor, None);
        assert_eq!(path, "/api/controls/pose");
        assert_eq!(body["actor"], actor);
        assert!(body.get("runId").is_none());
    }

    #[test]
    fn get_control_map_reads_without_control_and_the_two_edits_are_chain_steps() {
        assert!(READ_TOOLS.contains(&"get_control_map"));
        assert!(!READ_TOOLS.contains(&"make_control_map"));
        assert!(!READ_TOOLS.contains(&"set_pose"));
    }

    #[test]
    fn vfx_tools_send_the_agent_and_run() {
        let a = json!({"item": "c1", "target": {"what": "cup"}, "method": "select", "runId": "r9"});
        let actor = json!({"kind": "agent", "name": "claude"});
        let (path, body) = vfx_request("make_mask", a.as_object().unwrap(), &actor, Some("r1"));
        assert_eq!(path, "/api/vfx/mask");
        assert_eq!(
            body,
            json!({"item": "c1", "target": {"what": "cup"}, "method": "select", "actor": actor, "runId": "r1"})
        );
        for (tool, want) in [
            ("set_mask", "/api/vfx/mask/set"),
            ("subject_on_top", "/api/vfx/subject-on-top"),
            ("replace_background", "/api/vfx/replace-background"),
            ("remove_object", "/api/vfx/remove-object"),
            ("upscale_clip", "/api/vfx/upscale"),
        ] {
            assert_eq!(
                vfx_request(tool, a.as_object().unwrap(), &actor, None).0,
                want
            );
        }
        assert!(
            vfx_request("set_mask", a.as_object().unwrap(), &actor, None)
                .1
                .get("runId")
                .is_none()
        );
    }

    #[test]
    fn an_install_waiting_for_the_user_is_not_a_failure() {
        let r = install_answer(Err(core_err(409, "NeedsApproval", "asked the user"))).unwrap();
        assert_ne!(r.is_error, Some(true));
        let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
        assert_eq!(
            (v["waitingForUser"].as_bool(), v["message"].as_str()),
            (Some(true), Some("asked the user"))
        );
        let r = install_answer(Err(core_err(409, "TooBig", "needs 40 GB"))).unwrap();
        assert_eq!(
            (r.is_error, text_of(&r)),
            (Some(true), "needs 40 GB".to_string())
        );
        // A refusal that sends the user somewhere carries its code, url and settings, and says where to go.
        let mut gated = core_err(
            409,
            "NeedsAccount",
            "facebook/sam3 needs your Hugging Face account.",
        );
        if let ClientError::Core(c) = &mut gated {
            c.link = Some(Box::new(crate::CoreLink {
                url: Some("https://huggingface.co/facebook/sam3".into()),
                settings: Some("accounts".into()),
            }));
        }
        let r = install_answer(Err(gated)).unwrap();
        assert_eq!(r.is_error, Some(true));
        let v: Value = serde_json::from_str(&text_of(&r)).unwrap();
        assert_eq!(
            (
                v["error"].as_str(),
                v["url"].as_str(),
                v["settings"].as_str()
            ),
            (
                Some("NeedsAccount"),
                Some("https://huggingface.co/facebook/sam3"),
                Some("accounts")
            )
        );
        assert!(
            v["message"]
                .as_str()
                .unwrap()
                .ends_with("Open https://huggingface.co/facebook/sam3"),
            "{v}"
        );
        let r = install_answer(Ok(json!({"id": "j1"}))).unwrap();
        assert_ne!(r.is_error, Some(true));
        assert!(install_answer(Err(core_err(500, "Internal", "x"))).is_err());
    }

    #[test]
    fn recovery_next_names_the_run_the_render_and_the_report() {
        let v = json!({
            "runs": [{ "id": "r1", "description": "Tighten the intro", "steps": ["Trim", "Move"] }],
            "renders": [{ "outFile": "C:/out/a.mp4", "progress": 0.6 }],
            "crashes": [{ "message": "boom", "file": "C:/home/crashes/x.json" }],
        });
        assert_eq!(
            recovery_next(&v),
            "The run \"Tighten the intro\" (r1) was interrupted by a crash after 2 step(s). Check the timeline \
             (get_timeline), then finish it and call end_run with that id, or take it back with undo_run. Tell the user \
             which. A render to C:/out/a.mp4 stopped at 60%. Rendering to the same file again reuses the finished parts; \
             ask the user before you start it. OVS crashed (boom). A crash report was saved on this computer: \
             C:/home/crashes/x.json."
        );
    }

    #[test]
    fn recovery_next_says_which_project_file_was_put_back_and_how_far() {
        let v = json!({ "restored": [
            { "file": "C:/p/sequences/q1.json", "kept": "C:/p/sequences/q1.json.damaged-1", "to": "lastSave" },
            { "file": "C:/p/project.json", "kept": "k2", "to": "lastOpened" }
        ] });
        let said = recovery_next(&v);
        assert!(
            said.starts_with(
                "The project file C:/p/sequences/q1.json was damaged (a power cut can do this) and was put back from \
                 the project's history, with every edit in it. The damaged file is kept as \
                 C:/p/sequences/q1.json.damaged-1. Check the timeline (get_timeline) and tell the user. "
            ),
            "{said}"
        );
        assert!(said.contains("project.json was damaged"), "{said}");
        assert!(said.contains("later edits are lost"), "{said}");
        let v = json!({ "restored": [
            { "file": "C:/p/history/saving.json", "kept": "k3", "to": "asItIs" }
        ] });
        let said = recovery_next(&v);
        assert!(
            said.starts_with("A save of the project was cut off"),
            "{said}"
        );
        assert!(said.contains("k3") && !said.contains("put back"), "{said}");
    }

    #[test]
    fn recovery_next_names_each_interrupted_recording() {
        let v = json!({
            "recordings": [
                { "id": "2026-12-09_10-00-00", "dir": "media/recordings/2026-12-09_10-00-00", "startedAt": 1, "sources": ["screen", "mic"], "bytes": 10 },
                { "id": "2026-12-08_09-00-00", "dir": "media/recordings/2026-12-08_09-00-00", "startedAt": 0, "sources": ["systemSound"], "bytes": 5 }
            ],
        });
        assert_eq!(
            recovery_next(&v),
            "A recording (screen, mic) in media/recordings/2026-12-09_10-00-00 was cut off before it was saved; what \
             was recorded is kept. Tell the user they can put it on the timeline or delete it in OVS's recovery notice. \
             A recording (systemSound) in media/recordings/2026-12-08_09-00-00 was cut off before it was saved; what \
             was recorded is kept. Tell the user they can put it on the timeline or delete it in OVS's recovery notice."
        );
    }
}
