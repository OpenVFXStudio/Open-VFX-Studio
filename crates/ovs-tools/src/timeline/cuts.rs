//! `set_transition`, `remove_transition` and `set_fade`: what plays at the edges of clips and scenes.
use std::collections::HashSet;

use ovs_project::cuts::{self, Cut, CutAlign, Transition};
use ovs_project::effect_page::{CUT_PAGE_SETTINGS, EffectHeader, check_settings, is_cut_page};
use ovs_project::{Item, Project, Sequence, Track, TrackKind, parse_json, plan};
use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use super::{ASK_FIRST, View, ids_of, say, sec};
use crate::session::{ToolSession, arg_num, arg_str, fail, frames, json_result};
use crate::{ClientError, Core};

/// What a kind may be, for refusals.
const KINDS: &str = "It is dissolve, dip, push, wipe, zoom, whip, or a transition page: effects/<name>.html or kept:<id> (list_effects; get_guide(\"effects\") says how to write one)";

/// How a page's header says that it draws a transition, for refusals.
const PAGE_FORM: &str = r#"its header needs {"name": "progress", "kind": "number", "min": 0, "max": 1, "default": 0.5} and {"name": "side", "kind": "choice", "options": ["from", "to"], "default": "to"}"#;

/// Seconds of a new transition: the quick ones read as one movement only when they are short. The studio's `newLength`.
fn usual_sec(kind: &str) -> f64 {
    match kind {
        "push" => 0.7,
        "zoom" => 0.6,
        "whip" => 0.5,
        _ => 1.0,
    }
}

fn len(it: &Item) -> i64 {
    it.end() - it.start()
}

/// The two that meet at the end of an item.
struct Joint<'a> {
    row: usize,
    track: &'a Track,
    from: &'a Item,
    to: &'a Item,
}

/// The joint at the end of `id`, or why there is none.
fn joint<'a>(v: &'a View, id: &str) -> Result<Joint<'a>, String> {
    let (row, from) = v
        .items()
        .find(|(_, it)| it.id() == id)
        .ok_or_else(|| format!("no item {id}"))?;
    let track = &v.seq.tracks[row];
    if !cuts::can_cut(track.kind, from) {
        return Err(format!(
            "{id} is not a clip or a scene: only those have transitions"
        ));
    }
    let next = track.items.iter().find(|it| it.start() >= from.end());
    let Some(to) = next else {
        return Err(format!(
            "nothing comes after {id} on {}: a transition joins two that touch (fade it out with set_fade)",
            v.tracks[row].label()
        ));
    };
    if to.start() != from.end() || !cuts::can_cut(track.kind, to) {
        return Err(format!(
            "{id} ends at {} s and {} starts at {} s on {}: a transition joins two clips or scenes that touch (close_gap)",
            sec(from.end(), v.fps),
            to.id(),
            sec(to.start(), v.fps),
            v.tracks[row].label()
        ));
    }
    Ok(Joint {
        row,
        track,
        from,
        to,
    })
}

/// `j` and, unless `linked` is false, the cuts on other tracks between the partners of both its clips.
fn with_partners<'a>(v: &'a View, j: Joint<'a>, linked: bool) -> Vec<Joint<'a>> {
    let mut out = vec![];
    if linked {
        let with = |it: &Item| -> HashSet<String> {
            let ids = plan::with_linked(&v.seq, &[it.id().to_string()]);
            ids.into_iter().collect()
        };
        let (from, to) = (with(j.from), with(j.to));
        for (row, it) in v.items() {
            if row == j.row || it.end() != j.from.end() || !from.contains(it.id()) {
                continue;
            }
            out.extend(joint(v, it.id()).ok().filter(|k| to.contains(k.to.id())));
        }
    }
    out.insert(0, j);
    out
}

fn linked(a: &Map<String, Value>) -> bool {
    a.get("linked") != Some(&Value::Bool(false))
}

fn set_item(v: &View, it: &Item, patch: Value) -> Value {
    json!({"op": "setItem", "sequence": v.seq.id, "item": it.id(), "patch": patch, "expect": it.version()})
}

fn plan_of(ops: Vec<Value>) -> plan::Plan {
    plan::Plan {
        ops,
        ..Default::default()
    }
}

/// The sequence as a plan's `setItem` ops leave its transitions.
fn after(seq: &Sequence, ops: &[Value]) -> Sequence {
    let mut seq = seq.clone();
    for it in seq.tracks.iter_mut().flat_map(|t| &mut t.items) {
        let Some(t) = ops
            .iter()
            .find(|o| o["item"] == it.id())
            .and_then(|o| o["patch"].get("transition"))
        else {
            continue;
        };
        let t: Option<Transition> = serde_json::from_value(t.clone()).ok().flatten();
        match it {
            Item::Clip(c) => c.transition = t,
            Item::Scene(s) => s.transition = t,
            _ => {}
        }
    }
    seq
}

/// Settings given for a transition page: its own, of their kinds, and not the two OVS sets.
fn page_issue(header: &EffectHeader, given: &cuts::CutSettings) -> Result<(), String> {
    if let Some(name) = CUT_PAGE_SETTINGS.iter().find(|n| given.contains_key(**n)) {
        return Err(format!("OVS sets {name} itself, on every frame"));
    }
    check_settings(header, given)
}

/// What a call makes of the transition of a joint (`was`: the one there now). `page`: the header of the page asked for.
fn wanted(
    a: &Map<String, Value>,
    j: &Joint,
    own: bool,
    fps: f64,
    page: Option<&EffectHeader>,
) -> Result<Transition, String> {
    let was = j.from.transition().filter(|t| t.to == j.to.id());
    let asked = arg_str(a, "kind");
    // A sound track has no pictures to push or wipe: there it is a crossfade.
    let sound = j.track.kind == TrackKind::Audio;
    let kind = match (&asked, was) {
        _ if sound => "dissolve".to_string(),
        (Some(k), _) => k.clone(),
        (None, Some(t)) => t.kind.clone(),
        (None, None) => "dissolve".into(),
    };
    let short = len(j.from).min(len(j.to));
    let length = match (arg_num(a, "lengthSec"), was) {
        (Some(s), _) => frames(s, fps).max(1),
        (None, Some(t)) => t.length,
        (None, None) => frames(usual_sec(asked.as_deref().unwrap_or(&kind)), fps).clamp(1, short),
    };
    let align = match arg_str(a, "align").as_deref() {
        Some("start") => Some(CutAlign::Start),
        Some("end") => Some(CutAlign::End),
        Some(_) => None,
        None => was.and_then(|t| t.align),
    };
    let keeps = was.filter(|t| t.kind == kind);
    let mut settings = keeps.and_then(|t| t.settings.clone()).unwrap_or_default();
    if !sound && let Some(given) = a.get("settings") {
        let given: cuts::CutSettings = serde_json::from_value(given.clone())
            .map_err(|_| "a setting is a number, a word or true/false".to_string())?;
        if !cuts::is_cut_kind(&kind) {
            let Some(header) = page else {
                return Err(format!(
                    "give kind with the settings of a transition page (here {kind})"
                ));
            };
            page_issue(header, &given)?;
        }
        settings.extend(given);
    }
    if let Some(why) = cuts::cut_settings_issue(&kind, &settings) {
        return Err(why);
    }
    // The sound of a partner is on its own track, where the transition is the crossfade: it goes on all the same.
    let hard = match a.get("sound").and_then(Value::as_bool).filter(|_| own) {
        Some(s) => !s,
        None => was.is_some_and(|t| t.sound == Some(false)),
    };
    Ok(Transition {
        to: j.to.id().to_string(),
        kind,
        length,
        align,
        sound: hard.then_some(false),
        settings: (!settings.is_empty()).then_some(settings),
    })
}

fn refusal(why: Vec<String>, locked: &[String]) -> String {
    let mut out = why;
    if !locked.is_empty() {
        out.push(format!("Locked: {}. {ASK_FIRST}", locked.join(", ")));
    }
    out.join(" ")
}

impl ToolSession {
    /// `set_transition`: puts a transition on the cut after each item, or changes the one there.
    pub(crate) async fn set_transition<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let items = ids_of(a, "items");
        let mut a = a.clone();
        let mut page = None;
        if let Some(k) = arg_str(&a, "kind").filter(|k| !cuts::is_cut_kind(k)) {
            if !["effects/", "kept:", "builtin:"]
                .iter()
                .any(|p| k.starts_with(p))
            {
                return Ok(fail(format!("Invalid: no transition {k}. {KINDS}.")));
            }
            // Everything that can be refused is, before a page is copied into the project.
            if let Err(m) = self.pick_run(&a) {
                return Ok(fail(m));
            }
            let header = match self.page_header(c, &k, false).await? {
                Ok(h) => h,
                Err(e) => return Ok(e),
            };
            if !is_cut_page(&header) {
                return Ok(fail(format!(
                    "Invalid: {k} is an effect page, not a transition: {PAGE_FORM}. Put an effect on a clip with add_effect."
                )));
            }
            if let Some(given) = a.get("settings") {
                let given = serde_json::from_value(given.clone())
                    .map_err(|_| "a setting is a number, a word or true/false".to_string())
                    .and_then(|g| page_issue(&header, &g));
                if let Err(why) = given {
                    return Ok(fail(format!("Invalid: {why}.")));
                }
            }
            if !k.starts_with("effects/") {
                let body = json!({"use": k, "actor": self.actor()});
                let used = c.request("POST", "/api/effects/use", Some(&body)).await?;
                a.insert("kind".into(), used["path"].clone());
            }
            page = Some(header);
        }
        let (a, page) = (&a, page.as_ref());
        // The joints of a view, partners included; those on locked tracks as `s1 on Voice (A1)`; and what has none.
        let find = |v: &View| {
            let (mut free, mut locked, mut why) = (vec![], vec![], vec![]);
            let mut done = HashSet::new();
            for id in &items {
                let j = match joint(v, id) {
                    Ok(j) => j,
                    Err(e) => {
                        why.push(format!("No transition after {id}: {e}."));
                        continue;
                    }
                };
                for k in with_partners(v, j, linked(a)) {
                    let id = k.from.id().to_string();
                    if !done.insert(id.clone()) {
                        continue;
                    }
                    if k.track.locked {
                        locked.push(format!("{id} on {}", v.tracks[k.row].label()));
                    } else {
                        free.push(id);
                    }
                }
            }
            (free, locked, why)
        };
        let made = self.planned(c, a, &items, |v| {
            let (free, locked, why) = find(v);
            if free.is_empty() {
                return Err(refusal(why, &locked));
            }
            let mut ops = vec![];
            for id in &free {
                let j = joint(v, id)?;
                let t = wanted(a, &j, items.contains(id), v.fps, page)
                    .map_err(|e| format!("Invalid: {e}."))?;
                if j.from.transition() != Some(&t) {
                    ops.push(set_item(v, j.from, json!({ "transition": t })));
                }
            }
            Ok((plan_of(ops), free))
        });
        let done = match made.await? {
            Ok(d) => d,
            Err(e) => return Ok(e),
        };
        let v = &done.view;
        let (free, locked, why) = find(v);
        let seq = after(&v.seq, &done.plan.ops);
        let project: Option<Project> = parse_json(self.project(c).await?).ok();
        let (mut said, mut still, mut short) = (vec![], false, false);
        let (mut into, mut out_of) = (vec![], vec![]);
        let on: Vec<(usize, Cut)> = seq
            .tracks
            .iter()
            .enumerate()
            .flat_map(|(row, t)| cuts::track_cuts(t).into_iter().map(move |c| (row, c)))
            .collect();
        for id in &free {
            let Some((row, cut)) = on.iter().find(|(_, c)| c.from.id() == id) else {
                continue;
            };
            let mut one = json!({
                "item": id, "to": cut.to.id(), "track": v.tracks[*row].label(), "kind": cut.transition.kind,
                "cutSec": sec(cut.at, v.fps), "startSec": sec(cut.start, v.fps), "endSec": sec(cut.end, v.fps),
            });
            short |= cut.end - cut.start < cut.transition.length;
            if !cuts::is_cut_kind(&cut.transition.kind) {
                if matches!(cut.to, Item::Scene(_)) {
                    into.push(cut.to.id().to_string());
                } else if matches!(cut.from, Item::Scene(_)) {
                    out_of.push(id.clone());
                }
            }
            if let Some(p) = project
                .as_ref()
                .filter(|_| cut.track.kind == TrackKind::Video)
            {
                let (first, second) = cuts::held_frames(p, cut);
                let held = [("item", first), ("to", second)];
                let held: Map<String, Value> = held
                    .iter()
                    .filter(|(_, n)| *n > 0)
                    .map(|(k, n)| (k.to_string(), json!(sec(*n, v.fps))))
                    .collect();
                if !held.is_empty() {
                    still = true;
                    one["stillSec"] = json!(held);
                }
            }
            said.push(one);
        }
        let mut out = done.head();
        if done.plan.ops.is_empty() {
            out.insert("unchanged".into(), json!(true));
        }
        out.insert("transitions".into(), json!(said));
        let mut note = vec![];
        if !into.is_empty() {
            note.push(format!(
                "A transition page draws clips, not scenes: {} just dissolves in. For the page's own look there: \
                 remove_transition, save_frame of the last frame before the cut, add_clip it on a track above from the cut on, \
                 then add_effect the page on it with side \"from\" and set_keys its progress from 0 to 1. Or take a \
                 built-in kind, which does scenes.",
                into.join(", ")
            ));
        }
        if !out_of.is_empty() {
            note.push(format!(
                "{} is a scene, which a transition page does not draw: it stands under it as it is, and only the clip after \
                 it is drawn by the page. Look at it with get_frame.",
                out_of.join(", ")
            ));
        }
        if still {
            note.push(
                "A picture stands still for its stillSec: it has no more frames past the cut. If that shows, trim \
                 the clip back from the cut (trim_item, then close_gap), take a shorter lengthSec or another align."
                    .to_string(),
            );
        }
        if short {
            note.push(
                "One plays shorter than asked: a transition is never longer than the clips beside it."
                    .to_string(),
            );
        }
        say(&mut out, "note", note);
        let mut stopped = why;
        if !locked.is_empty() {
            stopped.push(format!("Not changed: {}. {ASK_FIRST}", locked.join(", ")));
        }
        say(&mut out, "stopped", stopped);
        Ok(json_result(&Value::Object(out)))
    }

    /// `remove_transition`: the hard cut again.
    pub(crate) async fn remove_transition<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let items = ids_of(a, "items");
        let made = self.planned(c, a, &items, |v| {
            let mut all: Vec<String> = vec![];
            for id in &items {
                // One that waits (its neighbour moved off) has no joint, and goes all the same.
                let found = match joint(v, id) {
                    Ok(j) => with_partners(v, j, linked(a)),
                    Err(_) => vec![],
                };
                let ids = found.iter().map(|k| k.from.id().to_string());
                for one in std::iter::once(id.clone()).chain(ids) {
                    if !all.contains(&one) {
                        all.push(one);
                    }
                }
            }
            all.retain(|id| {
                v.items()
                    .any(|(_, it)| it.id() == id && it.transition().is_some())
            });
            let (free, locked) = v.unlocked(&all);
            if free.is_empty() {
                let (_, held) = v.unlocked(&items);
                let locked = if locked.is_empty() { held } else { locked };
                let why = format!("There is no transition after {}.", items.join(", "));
                return Err(refusal(
                    if locked.is_empty() { vec![why] } else { vec![] },
                    &locked,
                ));
            }
            let ops = v
                .items()
                .filter(|(_, it)| free.iter().any(|id| id == it.id()))
                .map(|(_, it)| set_item(v, it, json!({ "transition": null })))
                .collect();
            Ok((plan_of(ops), free))
        });
        let done = match made.await? {
            Ok(d) => d,
            Err(e) => return Ok(e),
        };
        let mut out = done.head();
        let gone: Vec<&Value> = done.plan.ops.iter().map(|o| &o["item"]).collect();
        out.insert("removed".into(), json!(gone));
        Ok(json_result(&Value::Object(out)))
    }

    /// `set_fade`: fades at the ends of clips and scenes, picture and sound.
    pub(crate) async fn set_fade<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let items = ids_of(a, "items");
        let ends = [
            ("fadeIn", arg_num(a, "inSec")),
            ("fadeOut", arg_num(a, "outSec")),
        ];
        if ends.iter().all(|(_, s)| s.is_none()) {
            return Ok(fail(
                "Invalid: give inSec, outSec or both, in seconds (0 takes a fade away).",
            ));
        }
        // The fades of the named items and of the partners that begin or end with them: `(item, patch)`.
        let find = |v: &View| -> Vec<(String, Map<String, Value>)> {
            let mut out: Vec<(String, Map<String, Value>)> = vec![];
            for id in &items {
                let Some((_, held)) = v.items().find(|(_, it)| it.id() == id) else {
                    continue;
                };
                let own = if linked(a) {
                    plan::with_linked(&v.seq, std::slice::from_ref(id))
                } else {
                    vec![id.clone()]
                };
                for (row, it) in v.items() {
                    if !own.iter().any(|o| o == it.id())
                        || !cuts::can_cut(v.seq.tracks[row].kind, it)
                    {
                        continue;
                    }
                    let mut patch = Map::new();
                    for (k, s) in ends {
                        let meets = if k == "fadeIn" {
                            it.start() == held.start()
                        } else {
                            it.end() == held.end()
                        };
                        if let Some(s) = s.filter(|_| meets) {
                            let n = frames(s, v.fps).clamp(0, len(it));
                            patch.insert(k.into(), if n > 0 { json!(n) } else { Value::Null });
                        }
                    }
                    if patch.is_empty() || out.iter().any(|(o, _)| o == it.id()) {
                        continue;
                    }
                    out.push((it.id().to_string(), patch));
                }
            }
            out
        };
        let made = self.planned(c, a, &items, |v| {
            let all = find(v);
            if all.is_empty() {
                return Err("Invalid: only clips and scenes fade; for a caption or a blur use another tool.".into());
            }
            let ids: Vec<String> = all.iter().map(|(id, _)| id.clone()).collect();
            let (free, locked) = v.unlocked(&ids);
            if free.is_empty() {
                return Err(refusal(vec![], &locked));
            }
            let mut ops = vec![];
            for (id, patch) in all.iter().filter(|(id, _)| free.contains(id)) {
                let Some((_, it)) = v.items().find(|(_, it)| it.id() == id) else {
                    continue;
                };
                let (fade_in, fade_out) = it.fades();
                let same = |k: &str, now: Option<i64>| patch.get(k).is_none_or(|n| n.as_i64() == now);
                if !same("fadeIn", fade_in) || !same("fadeOut", fade_out) {
                    ops.push(set_item(v, it, json!(patch)));
                }
            }
            Ok((plan_of(ops), free))
        });
        let done = match made.await? {
            Ok(d) => d,
            Err(e) => return Ok(e),
        };
        let v = &done.view;
        let all = find(v);
        let ids: Vec<String> = all.iter().map(|(id, _)| id.clone()).collect();
        let (free, locked) = v.unlocked(&ids);
        let edges = cuts::sequence_edges(&v.seq);
        let (mut said, mut long, mut waits) = (vec![], false, vec![]);
        for (id, patch) in all.iter().filter(|(id, _)| free.contains(id)) {
            let Some((_, it)) = v.items().find(|(_, it)| it.id() == id) else {
                continue;
            };
            let (fade_in, fade_out) = it.fades();
            let mut one = json!({ "item": id });
            for (k, name, now) in [
                ("fadeIn", "inSec", fade_in),
                ("fadeOut", "outSec", fade_out),
            ] {
                let n = patch.get(k).map_or(now, Value::as_i64);
                if let Some(n) = n {
                    one[name] = json!(sec(n, v.fps));
                }
                let e = edges.get(id.as_str());
                let taken = e.is_some_and(|e| {
                    if k == "fadeIn" {
                        e.into.is_some()
                    } else {
                        e.out.is_some()
                    }
                });
                if taken && patch.get(k).is_some_and(Value::is_i64) {
                    waits.push(id.clone());
                }
            }
            long |= ends.iter().any(|(k, s)| {
                patch.contains_key(*k) && s.is_some_and(|s| frames(s, v.fps) > len(it))
            });
            said.push(one);
        }
        let mut out = done.head();
        if done.plan.ops.is_empty() {
            out.insert("unchanged".into(), json!(true));
        }
        out.insert("fades".into(), json!(said));
        let mut note = vec![];
        if long {
            note.push("A fade is at most as long as its clip.".to_string());
        }
        if !waits.is_empty() {
            note.push(format!(
                "There is a transition at that end of {}: the fade waits until it is removed.",
                waits.join(", ")
            ));
        }
        say(&mut out, "note", note);
        if !locked.is_empty() {
            let text = format!("Not changed: {}. {ASK_FIRST}", locked.join(", "));
            say(&mut out, "stopped", vec![text]);
        }
        Ok(json_result(&Value::Object(out)))
    }
}
