//! Runs every case of conformance/ops/*.json (see conformance/README.md) against `apply_json` and compares
//! state / inverse / touched / dirtySequences / error semantically: key order is ignored, numbers compare as f64.
use std::collections::HashMap;
use std::path::PathBuf;

use ovs_project::{Actor, ApplyOpts, Locks, Project, Sequence, State, apply_json, parse_json};
use serde_json::{Map, Value, json};

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/ops")
}

/// Semantic JSON equality; returns the path of the first difference.
fn diff(a: &Value, b: &Value, path: &str) -> Option<String> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            (x.as_f64() != y.as_f64()).then(|| format!("{path}: {a} != {b}"))
        }
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys()) {
                match (x.get(k), y.get(k)) {
                    (Some(p), Some(q)) => {
                        if let Some(d) = diff(p, q, &format!("{path}.{k}")) {
                            return Some(d);
                        }
                    }
                    _ => return Some(format!("{path}.{k}: present on one side only")),
                }
            }
            None
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Some(format!("{path}: length {} != {}", x.len(), y.len()));
            }
            x.iter()
                .zip(y)
                .enumerate()
                .find_map(|(i, (p, q))| diff(p, q, &format!("{path}[{i}]")))
        }
        _ => (a != b).then(|| format!("{path}: {a} != {b}")),
    }
}

fn to_state(w: &Value) -> State {
    let project: Project = parse_json(w["project"].clone()).expect("corpus project parses");
    let seqs: Vec<Sequence> = w["sequences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| parse_json(s.clone()).expect("corpus sequence parses"))
        .collect();
    State::new(project, seqs)
}

fn to_wire(s: &State) -> Value {
    json!({ "project": s.project, "sequences": s.sequences.values().collect::<Vec<_>>() })
}

fn probe(s: &State, items: &[Value]) -> (Value, Value) {
    let mut counts = Map::new();
    let mut found = Map::new();
    let want: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
    for q in s.sequences.values() {
        for t in &q.tracks {
            counts.insert(format!("{}/{}", q.id, t.id), json!(t.items.len()));
            for it in &t.items {
                if want.contains(&it.id()) {
                    found.insert(it.id().to_string(), serde_json::to_value(it).unwrap());
                }
            }
        }
    }
    (Value::Object(counts), Value::Object(found))
}

fn run_case(c: &Value) -> Result<(), String> {
    let mut state = to_state(&c["state"]);
    let original = state.clone();
    let actor: Actor =
        serde_json::from_value(c["actor"].clone()).map_err(|e| format!("actor: {e}"))?;
    let locks: Option<Locks> = c
        .get("locks")
        .map(|l| serde_json::from_value::<HashMap<String, Actor>>(l.clone()).expect("locks"));
    let ops = c["ops"].as_array().ok_or("ops is not an array")?;
    let result = apply_json(
        &mut state,
        &actor,
        ops,
        ApplyOpts {
            locks: locks.as_ref(),
        },
    );
    let expect = &c["expect"];
    if let Some(want) = expect.get("error") {
        let e = match result {
            Ok(_) => return Err(format!("expected error {want}, got success")),
            Err(e) => e,
        };
        if e.code != want["code"] {
            return Err(format!(
                "code {} != {} ({})",
                e.code, want["code"], e.message
            ));
        }
        match (want.get("item"), &e.item) {
            (Some(w), Some(g)) if w == g => {}
            (None, None) => {}
            (w, g) => return Err(format!("item {w:?} != {g:?} ({})", e.message)),
        }
        if state != original {
            return Err("a failed batch changed the state".into());
        }
        return Ok(());
    }
    let r = result.map_err(|e| format!("expected success, got {}: {}", e.code, e.message))?;
    let mut got = Map::new();
    if let Some(p) = c.get("probe") {
        let (counts, items) = probe(&state, p["items"].as_array().unwrap());
        got.insert("itemCounts".into(), counts);
        got.insert("items".into(), items);
    } else {
        got.insert("state".into(), to_wire(&state));
    }
    got.insert("inverse".into(), serde_json::to_value(&r.inverse).unwrap());
    got.insert("touched".into(), serde_json::to_value(&r.touched).unwrap());
    got.insert(
        "dirtySequences".into(),
        serde_json::to_value(&r.dirty_sequences).unwrap(),
    );
    match diff(&Value::Object(got), expect, "expect") {
        Some(d) => Err(d),
        None => Ok(()),
    }
}

#[test]
fn semantic_compare_ignores_key_order_and_number_form_only() {
    assert_eq!(
        diff(
            &json!({ "a": 1, "b": [1, 2] }),
            &json!({ "b": [1.0, 2], "a": 1.0 }),
            ""
        ),
        None
    );
    assert!(diff(&json!({ "a": 1 }), &json!({ "a": 2 }), "").is_some());
    assert!(diff(&json!({ "a": 1 }), &json!({ "a": 1, "b": null }), "").is_some());
    assert!(diff(&json!([1, 2]), &json!([2, 1]), "").is_some());
    assert!(diff(&json!("1"), &json!(1), "").is_some());
}

#[test]
fn conformance_ops_corpus() {
    let mut files: Vec<PathBuf> = std::fs::read_dir(corpus_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    assert!(
        !files.is_empty(),
        "no corpus files in {}",
        corpus_dir().display()
    );
    let mut failures = Vec::new();
    let mut total = 0;
    for f in &files {
        let cases: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(f).unwrap()).unwrap();
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let mut passed = 0;
        for c in &cases {
            match run_case(c) {
                Ok(()) => passed += 1,
                Err(e) => failures.push(format!(
                    "{name} / {}: {e}",
                    c["name"].as_str().unwrap_or("?")
                )),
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
