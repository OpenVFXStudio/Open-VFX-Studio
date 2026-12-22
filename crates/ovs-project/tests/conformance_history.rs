//! Runs every case of conformance/history/*.json (see conformance/README.md, "undo-plan cases") against
//! `History::undo_plan` + `apply_json`, mirroring `runHistoryCase` in packages/project/test/conformance-runner.ts.
//! `ops` and `conflicts` are compared in order (P11); JSON otherwise semantically.
use crate::common;

use std::path::PathBuf;

use common::{diff, to_state, to_wire};
use ovs_project::{
    Actor, ActorKind, ApplyOpts, Entry, History, Run, UndoTarget, apply_json, current_versions,
};
use serde_json::{Map, Value, json};

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/history")
}

fn run_case(c: &Value) -> Result<Value, String> {
    let mut state = to_state(&c["state"]);
    let versions = current_versions(&state);
    let entries: Vec<Entry> = serde_json::from_value(c["history"]["entries"].clone())
        .map_err(|e| format!("entries: {e}"))?;
    let runs: Vec<Run> =
        serde_json::from_value(c["history"]["runs"].clone()).map_err(|e| format!("runs: {e}"))?;
    let mut h = History::new(entries, runs);
    let target: UndoTarget =
        serde_json::from_value(c["target"].clone()).map_err(|e| format!("target: {e}"))?;
    let with_state = c["withState"].as_bool().unwrap_or(false);
    let force = c["force"].as_bool().unwrap_or(false);
    let plan = match h.undo_plan(
        &target,
        |id| versions.get(id).copied(),
        with_state.then_some(&state),
    ) {
        Ok(p) => p,
        Err(_) => return Ok(json!({ "throws": true })),
    };
    let applied = plan.conflicts.is_empty() || force;
    let mut out = Map::new();
    out.insert("ops".into(), json!(plan.ops));
    out.insert("conflicts".into(), json!(plan.conflicts));
    out.insert("applied".into(), json!(applied));
    if !applied {
        out.insert("undone".into(), json!(0));
        out.insert("markedUndone".into(), json!([]));
        out.insert("state".into(), to_wire(&state));
        return Ok(Value::Object(out));
    }
    let undone: usize = plan
        .ops
        .iter()
        .filter(|o| o["op"] == "restoreItems")
        .map(|o| o["items"].as_array().map_or(0, Vec::len))
        .sum();
    out.insert("undone".into(), json!(undone));
    let marked: Vec<String> = h
        .mark_undone(&target)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|e| e.id)
        .collect();
    out.insert("markedUndone".into(), json!(marked));
    if plan.ops.is_empty() {
        out.insert("state".into(), to_wire(&state));
        return Ok(Value::Object(out));
    }
    let actor = Actor {
        kind: ActorKind::Human,
        name: "josh".into(),
    };
    match apply_json(&mut state, &actor, &plan.ops, ApplyOpts::default()) {
        Err(e) => {
            out.remove("markedUndone");
            out.remove("undone");
            let mut err = json!({ "code": e.code });
            if let Some(item) = e.item {
                err["item"] = json!(item);
            }
            out.insert("error".into(), err);
        }
        Ok(r) => {
            out.insert("inverse".into(), json!(r.inverse));
            out.insert("touched".into(), json!(r.touched));
            out.insert("state".into(), to_wire(&state));
        }
    }
    Ok(Value::Object(out))
}

#[test]
fn conformance_history_corpus() {
    let mut files: Vec<PathBuf> = std::fs::read_dir(corpus_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    assert_eq!(
        files.len(),
        4,
        "expected undo-plan.json, non-item-guards.json, tracks.json and sound.json"
    );
    let mut failures = Vec::new();
    let mut total = 0;
    for f in &files {
        let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(f).unwrap()).unwrap();
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let mut passed = 0;
        for c in &cases {
            let case = c["name"].as_str().unwrap_or("?");
            let res = run_case(c).and_then(|got| {
                // P11: ops / conflicts order is exact; `diff` compares arrays in order already.
                match diff(&got, &c["expect"], "expect") {
                    Some(d) => Err(d),
                    None => Ok(()),
                }
            });
            match res {
                Ok(()) => passed += 1,
                Err(e) => failures.push(format!("{name} / {case}: {e}")),
            }
        }
        total += cases.len();
        println!("{name}: {passed}/{}", cases.len());
    }
    println!("total cases: {total}");
    assert!(
        failures.is_empty(),
        "{} failing case(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}
