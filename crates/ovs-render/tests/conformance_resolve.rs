//! Runs every case of conformance/resolve/*.json (see conformance/README.md) against `resolve_timeline` and
//! compares semantically: key order is ignored, numbers compare as f64.
use std::path::PathBuf;

use ovs_project::{Project, Sequence, State, parse_json};
use ovs_render::compose::resolve::{Range, resolve_timeline};
use serde_json::Value;

fn corpus_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance/resolve")
}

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

fn run_case(c: &Value) -> Result<(), String> {
    let project: Project = parse_json(c["project"].clone()).map_err(|e| e.to_string())?;
    let seqs: Vec<Sequence> = c["sequences"]
        .as_array()
        .ok_or("sequences")?
        .iter()
        .map(|s| parse_json(s.clone()).map_err(|e| e.to_string()))
        .collect::<Result<_, _>>()?;
    let state = State::new(project, seqs);
    let range = Range {
        start: c["range"]["start"].as_i64().ok_or("range.start")?,
        end: c["range"]["end"].as_i64().ok_or("range.end")?,
    };
    let seq = c["sequence"].as_str().ok_or("sequence")?;
    let dir = c["projectDir"].as_str().unwrap_or("");
    let got = match resolve_timeline(&state, seq, range, dir) {
        Ok(layers) => serde_json::json!({ "layers": layers }),
        Err(e) => serde_json::json!({ "error": { "code": e.code() } }),
    };
    match diff(&got, &c["expect"], "expect") {
        Some(d) => Err(d),
        None => Ok(()),
    }
}

#[test]
fn resolve_corpus_matches_typescript() {
    let mut files: Vec<_> = std::fs::read_dir(corpus_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    let (mut total, mut failures) = (0, vec![]);
    for f in files {
        let cases: Vec<Value> =
            serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        for c in cases {
            total += 1;
            if let Err(e) = run_case(&c) {
                failures.push(format!("{}: {e}", c["name"]));
            }
        }
    }
    assert_eq!(total, 116, "corpus size changed");
    assert!(
        failures.is_empty(),
        "{} of {total} failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn semantic_compare_flags_real_differences_only() {
    let a: Value = serde_json::from_str(r#"{"a":1,"b":[1.5,2]}"#).unwrap();
    let b: Value = serde_json::from_str(r#"{"b":[1.5,2.0],"a":1.0}"#).unwrap();
    assert!(diff(&a, &b, "").is_none());
    let c: Value = serde_json::from_str(r#"{"a":1,"b":[1.5,3]}"#).unwrap();
    assert!(diff(&a, &c, "").is_some());
}
