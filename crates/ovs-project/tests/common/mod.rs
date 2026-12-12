//! Helpers shared by the history / golden-folder tests.
#![allow(dead_code)]
use ovs_project::{Project, Sequence, State, parse_json};
use serde_json::{Value, json};

/// Semantic JSON equality (key order ignored, numbers compared as f64); returns the path of the first difference.
pub fn diff(a: &Value, b: &Value, path: &str) -> Option<String> {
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

/// `{ project, sequences: [...] }` (conformance wire state) -> State.
pub fn to_state(w: &Value) -> State {
    let project: Project = parse_json(w["project"].clone()).expect("project parses");
    let seqs: Vec<Sequence> = w["sequences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| parse_json(s.clone()).expect("sequence parses"))
        .collect();
    State::new(project, seqs)
}

pub fn to_wire(s: &State) -> Value {
    json!({ "project": s.project, "sequences": s.sequences.values().collect::<Vec<_>>() })
}
