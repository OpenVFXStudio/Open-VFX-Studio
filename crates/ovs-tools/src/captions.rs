//! `set_captions`: many caption lines at once (new ones, their words, times and looks) as one edit.
use std::collections::BTreeMap;

use ovs_project::caption_words::{even_words, retext, shift_words};
use ovs_project::plan::Plan;
use ovs_project::{CaptionLook, CaptionPlace, CaptionWord, Item, TrackKind, new_id, parse_json};
use rmcp::model::CallToolResult;
use serde_json::{Map, Value, json};

use super::{ASK_FIRST, View, find_track, new_track, open, sec, str_at, tracks_of};
use crate::session::{ToolSession, arg_num, arg_str, frames, json_result};
use crate::{ClientError, Core};

/// The fields a look has, as `set_captions` names them (tools.json).
const LOOK_KEYS: [&str; 17] = [
    "font",
    "size",
    "weight",
    "color",
    "outline",
    "outlineColor",
    "background",
    "backgroundOpacity",
    "shadow",
    "place",
    "dx",
    "dy",
    "width",
    "align",
    "spoken",
    "spokenColor",
    "reveal",
];

/// `given` over the look that is there: its fields change, the others stay; null takes the look off. `track`: the look of
/// the track, for one line's. Another place without a `dy` starts at that place's own height: what raises words at the
/// bottom of a tall picture would push them off its top.
fn look_over(
    track: Option<&CaptionLook>,
    now: Option<&CaptionLook>,
    given: &Value,
    whose: &str,
    size: (i64, i64),
) -> Result<Value, String> {
    if given.is_null() {
        return Ok(Value::Null);
    }
    let Some(set) = given.as_object() else {
        return Err(format!(
            "Invalid: the look of {whose} is an object, or null to take it off."
        ));
    };
    if let Some(k) = set.keys().find(|k| !LOOK_KEYS.contains(&k.as_str())) {
        return Err(format!(
            "Invalid: a look has no '{k}' ({whose}); it has {}.",
            LOOK_KEYS.join(", ")
        ));
    }
    let mut look = match serde_json::to_value(now.cloned().unwrap_or_default()) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    };
    look.extend(set.clone());
    let read = parse_json::<CaptionLook>(Value::Object(look.clone()))
        .map_err(|e| format!("Invalid: the look of {whose}: {e}"))?;
    let shown = CaptionLook::of(track, now).unwrap_or_default();
    let place = |l: &CaptionLook| l.place.unwrap_or(CaptionPlace::Bottom);
    if set.contains_key("place") && !set.contains_key("dy") && place(&read) != place(&shown) {
        let dy = CaptionLook::fresh_dy(place(&read), size.0, size.1);
        if dy != shown.dy.unwrap_or(0) {
            look.insert("dy".into(), json!(dy));
        }
    }
    Ok(Value::Object(look))
}

/// A line that stays or is new, where it ends up.
struct Placed {
    start: i64,
    end: i64,
    name: String,
}

struct Lines<'a> {
    v: &'a View,
    /// The track new lines go to, and the look it has once this is done.
    track: (String, Option<CaptionLook>),
    /// Edits of words and looks, and shorter ends: they fit whatever moves after them.
    first: Vec<Value>,
    /// The lines that change place: `(id, new start, its length while it moves)`.
    moves: Vec<(String, i64, i64)>,
    longer: Vec<Value>,
    added: Vec<Value>,
    created: Vec<String>,
}

impl Lines<'_> {
    /// The look of a track once this is done.
    fn look_of(&self, track: &str) -> Option<&CaptionLook> {
        if self.track.0 == track {
            return self.track.1.as_ref();
        }
        let t = self.v.seq.tracks.iter().find(|t| t.id == track)?;
        t.look.as_ref()
    }

    fn op(&self, op: &str, more: Value) -> Value {
        let mut o = Map::new();
        o.insert("op".into(), json!(op));
        o.insert("sequence".into(), json!(self.v.seq.id));
        o.extend(more.as_object().cloned().unwrap_or_default());
        Value::Object(o)
    }

    /// A time given, in frames.
    fn at(&self, line: &Map<String, Value>, k: &str) -> Option<i64> {
        arg_num(line, k).map(|s| frames(s, self.v.fps))
    }

    /// The words given for a line of `text` from `start` to `end`: they need not be written just as the text is.
    fn words(
        &self,
        given: &Value,
        text: &str,
        start: i64,
        end: i64,
    ) -> Result<Option<Vec<CaptionWord>>, String> {
        let Some(list) = given.as_array() else {
            let even = given == "even";
            return Ok(even.then(|| even_words(text, end - start)).flatten());
        };
        let mut words: Vec<CaptionWord> = vec![];
        for w in list.iter().filter_map(Value::as_object) {
            let (from, to) = (self.at(w, "startSec"), self.at(w, "endSec"));
            let (Some(from), Some(to)) = (from, to) else {
                return Err("Invalid: a word needs text, startSec and endSec.".to_string());
            };
            let late = words.last().is_some_and(|l| l.start > from - start);
            if to < from || late {
                return Err(format!(
                    "Invalid: the words of \"{text}\" go in the order they are said, each from its startSec to its endSec."
                ));
            }
            words.push(CaptionWord {
                text: arg_str(w, "text").unwrap_or_default(),
                start: from - start,
                end: to - start,
            });
        }
        Ok(retext(&words, text, end - start))
    }

    fn change(&mut self, line: &Map<String, Value>, id: &str) -> Result<(), String> {
        let found = self.v.items().find(|(_, it)| it.id() == id);
        let Some((t, Item::Caption(c))) = found else {
            return Err(format!("Invalid: {id} is no caption."));
        };
        if self.v.seq.tracks[t].locked {
            let on = self.v.tracks[t].label();
            return Err(format!(
                "Locked: nothing was changed: {id} is on {on}. {ASK_FIRST}"
            ));
        }
        if line.get("delete") == Some(&Value::Bool(true)) {
            self.first.push(self.op("deleteItem", json!({"item": id})));
            return Ok(());
        }
        let mut patch = Map::new();
        if let Some(text) = line.get("text") {
            patch.insert("text".into(), text.clone());
        }
        if let Some(look) = line.get("look") {
            let on = self.look_of(&self.v.seq.tracks[t].id);
            let look = look_over(on, c.look.as_ref(), look, id, self.v.size)?;
            patch.insert("look".into(), look);
        }
        let start = self.at(line, "startSec").unwrap_or(c.start);
        // Only the start given: the line keeps its length.
        let end = self.at(line, "endSec").unwrap_or(start + c.duration);
        if end <= start {
            return Err(format!("Invalid: endSec of {id} must be after its start."));
        }
        let text = arg_str(line, "text").unwrap_or_else(|| c.text.clone());
        if let Some(words) = line.get("words") {
            let words = self.words(words, &text, start, end)?;
            patch.insert("words".into(), json!(words));
        } else if let Some(words) = c.words.as_ref()
            && start != c.start
            && end - start != c.duration
        {
            // Another start and another length: the words stay where they are said. (The same length is a move.)
            let words = retext(&shift_words(words, c.start - start), &text, end - start);
            patch.insert("words".into(), json!(words));
        }
        if !patch.is_empty() {
            self.first
                .push(self.op("setItem", json!({"item": id, "patch": patch})));
        }
        let len = c.duration.min(end - start);
        if len < c.duration {
            let to = json!({"item": id, "edge": "end", "to": c.start + len});
            self.first.push(self.op("trimItem", to));
        }
        if start != c.start {
            self.moves.push((id.to_string(), start, len));
        }
        if end - start > len {
            let to = json!({"item": id, "edge": "end", "to": end});
            self.longer.push(self.op("trimItem", to));
        }
        Ok(())
    }

    fn add(&mut self, line: &Map<String, Value>, track: &str) -> Result<(), String> {
        let text = arg_str(line, "text").unwrap_or_default();
        let times = (self.at(line, "startSec"), self.at(line, "endSec"));
        let (Some(start), Some(end), false) = (times.0, times.1, text.is_empty()) else {
            return Err(
                "Invalid: a new line needs text, startSec and endSec; to change a line, give its item."
                    .to_string(),
            );
        };
        if end <= start {
            return Err(format!(
                "Invalid: endSec of \"{text}\" must be after its startSec."
            ));
        }
        let id = new_id("i");
        let mut item = json!({"type": "caption", "id": id, "start": start, "duration": end - start, "text": text, "style": "default"});
        if let Some(look) = line.get("look").filter(|l| !l.is_null()) {
            let whose = format!("\"{text}\"");
            item["look"] = look_over(self.look_of(track), None, look, &whose, self.v.size)?;
        }
        if let Some(words) = line.get("words")
            && let Some(words) = self.words(words, &text, start, end)?
        {
            item["words"] = json!(words);
        }
        self.added
            .push(self.op("addItem", json!({"track": track, "item": item})));
        self.created.push(id);
        Ok(())
    }

    /// The moves in an order in which each finds its place free: those that go earlier from the first on, those that go
    /// later from the last back. None when two lines trade places, which no order of single moves does.
    fn moves(&self) -> Option<Vec<Value>> {
        let gone = |id: &str| {
            let del = |o: &Value| o["op"] == "deleteItem" && str_at(o, "item") == id;
            self.first.iter().any(del)
        };
        let len: BTreeMap<&str, i64> = self
            .first
            .iter()
            .filter(|o| o["op"] == "trimItem")
            .map(|o| (str_at(o, "item"), o["to"].as_i64().unwrap_or_default()))
            .collect();
        let mut on: BTreeMap<String, (usize, i64, i64)> = BTreeMap::new();
        for (t, it) in self.v.items() {
            if self.v.seq.tracks[t].kind == TrackKind::Caption && !gone(it.id()) {
                let end = len.get(it.id()).copied().unwrap_or(it.end());
                on.insert(it.id().to_string(), (t, it.start(), end));
            }
        }
        let mut left = self.moves.clone();
        left.sort_by_key(|m| m.1);
        let mut out = Vec::new();
        while !left.is_empty() {
            let before = left.len();
            for back in [false, true] {
                if back {
                    left.reverse();
                }
                left.retain(|(id, start, len)| {
                    let track = on[id].0;
                    let taken = on.iter().any(|(k, &(t, s, e))| {
                        k != id && t == track && s < start + len && e > *start
                    });
                    if !taken {
                        on.insert(id.clone(), (track, *start, start + len));
                        out.push(self.op("moveItem", json!({"item": id, "start": start})));
                    }
                    taken
                });
                if back {
                    left.reverse();
                }
            }
            if left.len() == before {
                return None;
            }
        }
        Some(out)
    }

    /// Two lines of one track over each other once all is done: refused before anything is changed.
    fn clash(&self, ops: &[Value]) -> Option<String> {
        let mut at: BTreeMap<String, (String, Placed)> = BTreeMap::new();
        for (t, it) in self.v.items() {
            if let Item::Caption(c) = it {
                let p = Placed {
                    start: c.start,
                    end: c.start + c.duration,
                    name: format!("{} (\"{}\")", c.id, c.text),
                };
                at.insert(c.id.clone(), (self.v.seq.tracks[t].id.clone(), p));
            }
        }
        for o in ops {
            let id = str_at(o, "item");
            match str_at(o, "op") {
                "deleteItem" => {
                    at.remove(id);
                }
                "moveItem" => {
                    if let Some((_, p)) = at.get_mut(id) {
                        let len = p.end - p.start;
                        p.start = o["start"].as_i64().unwrap_or_default();
                        p.end = p.start + len;
                    }
                }
                "trimItem" => {
                    if let Some((_, p)) = at.get_mut(id) {
                        p.end = o["to"].as_i64().unwrap_or_default();
                    }
                }
                "addItem" => {
                    let i = &o["item"];
                    let start = i["start"].as_i64().unwrap_or_default();
                    let p = Placed {
                        start,
                        end: start + i["duration"].as_i64().unwrap_or_default(),
                        name: format!("the new line \"{}\"", str_at(i, "text")),
                    };
                    at.insert(str_at(i, "id").into(), (str_at(o, "track").into(), p));
                }
                _ => {}
            }
        }
        let mut all: Vec<&(String, Placed)> = at.values().collect();
        all.sort_by(|a, b| (&a.0, a.1.start).cmp(&(&b.0, b.1.start)));
        let pair = all
            .windows(2)
            .find(|w| w[0].0 == w[1].0 && w[0].1.end > w[1].1.start)?;
        let (one, two) = (&pair[0].1, &pair[1].1);
        Some(format!(
            "Overlap: {} would run to {} s, and {} starts at {} s on the same track. Lines of one track cannot lie \
             over each other: change the times, or delete one.",
            one.name,
            sec(one.end, self.v.fps),
            two.name,
            sec(two.start, self.v.fps)
        ))
    }
}

/// Everything `set_captions` does.
fn plan(v: &View, a: &Map<String, Value>) -> Result<Plan, String> {
    let empty = Vec::new();
    let lines = a.get("lines").and_then(Value::as_array).unwrap_or(&empty);
    let lines: Vec<&Map<String, Value>> = lines.iter().filter_map(Value::as_object).collect();
    let look = a.get("look");
    if lines.is_empty() && look.is_none() {
        return Err("Invalid: give lines, look or file.".to_string());
    }
    let adds = lines.iter().any(|l| !l.contains_key("item"));
    let mut ops = Vec::new();
    // Where new lines and the track's look go: the track named, else the first that may be written on, else a new one.
    let mut track = None;
    if let Some(want) = arg_str(a, "track") {
        track = Some(find_track(&v.raw, &want)?.id);
    } else if adds || look.is_some() {
        let mut all = tracks_of(&v.raw).iter();
        let first = all.find(|t| t["kind"] == "caption" && open(t));
        track = first.map(|t| str_at(t, "id").to_string());
    }
    let there = track
        .as_ref()
        .and_then(|id| v.seq.tracks.iter().find(|t| &t.id == id));
    if let Some(t) = there {
        let label = v.track(&t.id).map_or_else(String::new, |r| r.label());
        if t.kind != TrackKind::Caption {
            return Err(format!("Invalid: {label} is no caption track."));
        }
        if t.locked && (adds || look.is_some()) {
            return Err(format!(
                "Locked: nothing was changed: {label} is locked. {ASK_FIRST}"
            ));
        }
    } else if adds || look.is_some() {
        let (made, t) = new_track(&v.raw, "caption", None, v.size);
        ops.extend(made);
        track = Some(t.id);
    }
    let fresh_look = CaptionLook::fresh(v.size.0, v.size.1);
    let mut look_then = None;
    if let Some(id) = &track {
        let now = match there {
            Some(t) => t.look.as_ref(),
            None => Some(&fresh_look),
        };
        look_then = now.cloned();
        // The first line of a track gives it a look: drawn the same in the preview and the render.
        let fresh = adds && now.is_none() && there.is_some_and(|t| t.items.is_empty());
        let now = now.or(fresh.then_some(&fresh_look));
        let set = match look {
            Some(l) => Some(look_over(None, now, l, "the track", v.size)?),
            None => fresh.then(|| json!(fresh_look)),
        };
        if let Some(l) = set {
            look_then = parse_json(l.clone()).ok();
            ops.push(
                json!({"op": "setTrack", "sequence": v.seq.id, "track": id, "patch": {"look": l}}),
            );
        }
    }
    let mut p = Lines {
        v,
        track: (track.clone().unwrap_or_default(), look_then),
        first: Vec::new(),
        moves: Vec::new(),
        longer: Vec::new(),
        added: Vec::new(),
        created: Vec::new(),
    };
    for l in lines {
        match arg_str(l, "item") {
            Some(id) => p.change(l, &id)?,
            None => p.add(l, track.as_deref().unwrap_or_default())?,
        }
    }
    let ended: Vec<Value> = [
        p.first.clone(),
        p.moves
            .iter()
            .map(|(id, start, _)| p.op("moveItem", json!({"item": id, "start": start})))
            .collect(),
        p.longer.clone(),
        p.added.clone(),
    ]
    .concat();
    if let Some(why) = p.clash(&ended) {
        return Err(why);
    }
    let moves = p.moves().ok_or(
        "Overlap: some lines would trade places. Change their words instead, or do it in two calls.",
    )?;
    let created = p.created;
    ops.extend([p.first, moves, p.longer, p.added].concat());
    Ok(Plan {
        ops,
        created,
        ..Default::default()
    })
}

impl ToolSession {
    pub(crate) async fn set_captions<C: Core>(
        &self,
        c: &C,
        a: &Map<String, Value>,
    ) -> Result<CallToolResult, ClientError> {
        let lines = a.get("lines").and_then(Value::as_array);
        let named: Vec<String> = lines
            .into_iter()
            .flatten()
            .filter_map(|l| Some(l.get("item")?.as_str()?.to_string()))
            .collect();
        let made = self.planned(c, a, &named, |v| Ok((plan(v, a)?, named.clone())));
        let done = match made.await? {
            Ok(d) => d,
            Err(e) => return Ok(e),
        };
        let gone: Vec<&str> = done
            .plan
            .ops
            .iter()
            .filter(|o| o["op"] == "deleteItem")
            .map(|o| str_at(o, "item"))
            .collect();
        let changed: Vec<&String> = named
            .iter()
            .filter(|id| !gone.contains(&id.as_str()))
            .collect();
        // The track of the ops that name one: a new track's id is made once, with the plan.
        let track = done
            .plan
            .ops
            .iter()
            .find_map(|o| Some(o.get("track").or_else(|| o.get("id"))?.clone()));
        let mut out = done.head();
        if let Some(t) = track {
            out.insert("track".into(), t);
        }
        out.insert("created".into(), json!(done.created()));
        out.insert("changed".into(), json!(changed));
        out.insert("deleted".into(), json!(gone));
        Ok(json_result(&Value::Object(out)))
    }
}
