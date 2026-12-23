//! Runs conformance/plan/plan-cases.json (written from packages/project/src/plan.ts, see conformance/README.md) against
//! the Rust plans, their ops through the real `apply_json`. `PLAN_CASES=<file>` runs another file of the same format.
use std::path::PathBuf;

use ovs_project::plan::{
    MoveBy, Plan, Why, close_gap, detach_audio, duplicate_items, insert_gap, move_items,
    ripple_delete, with_linked,
};
use ovs_project::place::{PlaceMode, place_clip};
use ovs_project::replace::{ReplaceOpts, Said, WhenShort, replace_clip};
use ovs_project::settings::{Setting, SettingsFrom, paste_settings};
use ovs_project::{Actor, ActorKind, ApplyOpts, AssetKind, State, apply_json};
use serde_json::{Value, json};

use crate::common::{diff, to_state, to_wire};

fn human() -> Actor {
    Actor {
        kind: ActorKind::Human,
        name: "josh".into(),
    }
}

fn ids(v: &Value) -> Vec<String> {
    serde_json::from_value(v.clone()).expect("a list of ids")
}

/// `i-1, l-2, t-3`: one counter over all prefixes.
fn counter() -> impl FnMut(&str) -> String {
    let mut n = 0;
    move |prefix| {
        n += 1;
        format!("{prefix}-{n}")
    }
}

fn call(state: &State, sequence: &str, c: &Value, said: &mut Option<Said>) -> Plan {
    let seq = &state.sequences[sequence];
    let mut new_id = counter();
    let int = |k: &str| c[k].as_i64().unwrap_or(0);
    match c["fn"].as_str().unwrap() {
        "rippleDelete" => ripple_delete(seq, &ids(&c["items"])),
        "closeGap" => close_gap(seq, c["track"].as_str().unwrap(), int("at")),
        "insertGap" => {
            let tracks = c.get("tracks").map(ids);
            insert_gap(seq, int("at"), int("length"), tracks.as_deref())
        }
        "detachAudio" => {
            let has_audio = |a: &str| {
                let a = state.project.assets.get(a);
                a.is_some_and(|a| a.kind == AssetKind::Video && a.has_audio)
            };
            detach_audio(seq, &ids(&c["items"]), has_audio, &mut new_id)
        }
        "duplicateItems" => duplicate_items(seq, &ids(&c["items"]), &mut new_id),
        "placeClip" => {
            let mode = match c["mode"].as_str() {
                Some("insert") => PlaceMode::Insert,
                _ => PlaceMode::Overwrite,
            };
            let linked = c["linked"] != false;
            let track = c["track"].as_str().unwrap();
            place_clip(
                state,
                sequence,
                track,
                &c["clip"],
                mode,
                linked,
                &mut new_id,
            )
        }
        "moveItems" => {
            let by = MoveBy {
                delta: int("delta"),
                track_delta: int("trackDelta"),
                kind: c
                    .get("kind")
                    .map(|k| serde_json::from_value(k.clone()).unwrap()),
                keep_tracks: c["keepTracks"] == true,
            };
            move_items(seq, &ids(&c["items"]), by, &mut new_id)
        }
        "replaceClip" => {
            let file = &state.project.assets[c["asset"].as_str().unwrap()];
            let o = ReplaceOpts {
                linked: c["linked"] != false,
                from: c["from"].as_i64(),
                short: match c["short"].as_str() {
                    Some("cut") => Some(WhenShort::Cut),
                    Some("slow") => Some(WhenShort::Slow),
                    _ => None,
                },
            };
            let assets = |a: &str| state.project.assets.get(a);
            let (plan, told) = replace_clip(seq, c["item"].as_str().unwrap(), file, o, &assets);
            *said = Some(told);
            plan
        }
        "pasteSettings" => {
            let mut from: Vec<SettingsFrom> = Vec::new();
            for t in &seq.tracks {
                for it in t
                    .items
                    .iter()
                    .filter(|i| ids(&c["from"]).iter().any(|f| f == i.id()))
                {
                    from.push(SettingsFrom {
                        item: it.clone(),
                        track: t.kind,
                        at: None,
                    });
                }
            }
            let first = from.iter().map(|f| f.item.start()).min().unwrap_or(0);
            for f in &mut from {
                f.at = c
                    .get("at")
                    .map(|a| a.as_i64().unwrap() + first - f.item.start());
            }
            let what = ids(&c["what"]);
            let what: Vec<_> = what.iter().filter_map(|w| Setting::named(w)).collect();
            let asset = |a: &str| state.project.assets.get(a).map(|a| (a.kind, a.has_audio));
            paste_settings(
                seq,
                &from,
                &ids(&c["items"]),
                &what,
                c["keys"] == true,
                &asset,
            )
        }
        other => panic!("no planner {other}"),
    }
}

fn run_case(c: &Value) -> Result<(), String> {
    let mut state = to_state(&c["state"]);
    let mut said = None;
    let plan = call(
        &state,
        c["sequence"].as_str().unwrap(),
        &c["call"],
        &mut said,
    );
    if !plan.ops.is_empty() {
        apply_json(&mut state, &human(), &plan.ops, ApplyOpts::default())
            .map_err(|e| format!("{e}\n{}", json!(plan.ops)))?;
    }
    let mut got = json!({ "state": to_wire(&state), "stopped": plan.stopped });
    if c["expect"].get("created").is_some() {
        got["created"] = json!(plan.created);
    }
    if let Some(said) = said {
        got["said"] = json!(said);
    }
    diff(&got, &c["expect"], "").map_or(Ok(()), Err)
}

#[test]
fn conformance_plan_cases() {
    let shared = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../conformance/plan/plan-cases.json"
    );
    let file = std::env::var_os("PLAN_CASES").map_or_else(|| shared.into(), PathBuf::from);
    let cases: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).expect("the cases parse");
    assert!(cases.len() > 80, "{} cases", cases.len());
    let failures: Vec<String> = cases
        .iter()
        .filter_map(|c| run_case(c).err().map(|e| format!("{}: {e}", c["name"])))
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {} failed\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}

/// V1: a 0-10, b 10-20 (its sound s on A1, linked), c 20-30. V2: t 8-16, u 20-25.
fn spanned() -> State {
    let clip = |id: &str, start: i64, end: i64, more: Value| {
        let mut c = json!({ "id": id, "type": "clip", "version": 3, "asset": "a1", "start": start, "in": 0, "out": end - start,
            "volumeDb": 0, "transform": { "x": 0, "y": 0, "scale": 1, "rotation": 0, "opacity": 1 } });
        for (k, v) in more.as_object().unwrap() {
            c[k] = v.clone();
        }
        c
    };
    let link = json!({ "link": "l1" });
    to_state(&json!({
        "project": { "schema": 1, "id": "p1", "name": "Plans", "fps": 30, "width": 1920, "height": 1080, "sampleRate": 48000,
            "mainSequence": "q1", "sequenceIds": ["q1"], "assets": {}, "settings": { "loudnessLufs": -14 } },
        "sequences": [{ "id": "q1", "name": "Main", "markers": [], "comments": [], "tracks": [
            { "id": "V1", "kind": "video", "name": "V1", "muted": false, "items": [
                clip("a", 0, 10, json!({})), clip("b", 10, 20, link.clone()), clip("c", 20, 30, json!({}))] },
            { "id": "V2", "kind": "video", "name": "V2", "muted": false, "items": [
                clip("t", 8, 16, json!({})), clip("u", 20, 25, json!({}))] },
            { "id": "A1", "kind": "audio", "name": "A1", "muted": false, "items": [clip("s", 10, 20, link)] },
        ] }],
    }))
}

/// What the words for an agent are made of: the item in the way, where it ends, and how much is left open.
#[test]
fn a_ripple_that_stops_says_what_is_in_the_way() {
    let st = spanned();
    let seq = &st.sequences["q1"];
    let p = ripple_delete(seq, &with_linked(seq, &["b".to_string()]));
    let s = p.stopped.expect("it stops");
    assert_eq!((s.why, s.track.as_deref()), (Why::Collision, Some("V2")));
    assert_eq!(
        (s.item.as_deref(), s.until, s.short),
        (Some("t"), Some(16), 6)
    );
    let by = s.held.expect("what holds it").by;
    let by: Vec<_> = by.iter().map(|h| (&*h.track, &*h.item, h.until)).collect();
    assert_eq!(by, [("V2", "t", 16)]);
    assert_eq!(p.shifted, -4);
    let named = |op: &str| -> Vec<&str> {
        let of = p.ops.iter().filter(|o| o["op"] == op);
        of.map(|o| o["item"].as_str().unwrap()).collect()
    };
    assert_eq!(named("deleteItem"), ["b", "s"]);
    assert_eq!(named("moveItem"), ["c", "u"]);
    assert!(
        p.ops.iter().all(|o| o["expect"] == 3),
        "the version each was planned for"
    );
}
